//! The processes of the terminals. Each has a thread that reads what they print and writes what the
//! user types, over a pseudoterminal of the system.
//!
//! The one who reads the output says how much of it is done with ([`Message::Took`]). When it is far
//! behind, nothing more is read, so the program waits in its `write` as in any other terminal: a fast
//! output fills no memory, and `ctrl-c` is not behind all of it.

mod processes;

use std::{
    collections::{HashMap, VecDeque},
    env,
    io::{self, ErrorKind, Read, Write},
    num::NonZeroUsize,
    path::{Path, PathBuf},
    process::ExitStatus,
    sync::Arc,
};

use alacritty_terminal::{
    event::WindowSize,
    tty::{self, EventedPty, EventedReadWrite, Options, Pty, Shell},
};
use anyhow::{Context, Result};
use crossbeam_channel::{Receiver, Sender};
use directories::BaseDirs;
use polling::{Event, PollMode, Poller};
use rpc::{
    core::CoreRpcHandler,
    terminal::{TermId, TerminalProfile},
};
use std::fs::File;

use rustix::{
    io::{FdFlags, fcntl_setfd},
    termios::{Winsize, tcsetwinsize},
};

pub use processes::{folder_of, running_in};

/// How much is read at once. Then the messages have their turn, however fast the output is.
const READ_BUFFER_SIZE: usize = 0x1_0000;

/// How much output may be on its way to the reader.
const LIMIT: usize = 8 * READ_BUFFER_SIZE;

/// How much is read after the end of the shell. What it printed is less, the rest would come from what it
/// left in the background.
const REST: usize = LIMIT;

const PTY_READ_WRITE_TOKEN: usize = 0;
const PTY_CHILD_EVENT_TOKEN: usize = 1;

/// What a terminal is told.
pub enum Message {
    Input(Vec<u8>),
    Resize {
        width: usize,
        height: usize,
        /// The width and the height of one cell in pixels, by which programs draw pictures. Zeros when it
        /// is not known.
        cell: (u16, u16),
    },
    /// The reader is done with that many bytes of the output.
    Took(usize),
    /// Ends the shell and all that runs in it.
    Close,
}

pub struct TerminalSender {
    tx: Sender<Message>,
    poller: Arc<Poller>,
}

impl TerminalSender {
    pub fn send(&self, message: Message) {
        if self.tx.send(message).is_err() {
            // The terminal's loop has ended, as it does when its shell exits, and took the
            // receiver along: there is no one left to tell, which is no error.
            tracing::debug!("a message for a terminal that has ended is dropped");
            return;
        }
        if let Err(err) = self.poller.notify() {
            tracing::error!(
                "a terminal could not be woken for its message: {err:?}"
            );
        }
    }
}

pub struct Terminal {
    term_id: TermId,
    poller: Arc<Poller>,
    pty: Pty,
    rx: Receiver<Message>,
    tx: Sender<Message>,
}

impl Terminal {
    /// Starts the program of the profile, or the shell of the user without one.
    ///
    /// # Errors
    ///
    /// Fails when the system has no terminal to give or the program does not start.
    pub fn new(
        term_id: TermId,
        profile: TerminalProfile,
        width: usize,
        height: usize,
    ) -> Result<Terminal> {
        let poller = Poller::new()?.into();
        let working_directory = working_directory(&profile);
        let options = Options {
            shell: profile.command.map(|command| {
                Shell::new(command, profile.arguments.unwrap_or_default())
            }),
            working_directory,
            env: environment(profile.environment.unwrap_or_default()),
            ..Options::default()
        };
        let pty = tty::new(&options, window_size(width, height), 0)?;
        // Another program that Aigent starts would hold the terminal open after its end.
        fcntl_setfd(pty.file(), FdFlags::CLOEXEC)
            .context("the terminal cannot be kept from other programs")?;
        let (tx, rx) = crossbeam_channel::unbounded();
        Ok(Terminal {
            term_id,
            poller,
            pty,
            rx,
            tx,
        })
    }

    #[must_use]
    pub fn process_id(&self) -> u32 {
        self.pty.child().id()
    }

    #[must_use]
    pub fn sender(&self) -> TerminalSender {
        TerminalSender {
            tx: self.tx.clone(),
            poller: self.poller.clone(),
        }
    }

    /// Reads and writes until the shell ends or is told to. After this nothing of it runs.
    pub fn run(mut self, core_rpc: &CoreRpcHandler) {
        let status = self.serve(core_rpc);
        if let Err(err) = self.pty.deregister(&self.poller) {
            tracing::debug!(
                "the PTY of the terminal {:?} could not be deregistered: {err:?}",
                self.term_id
            );
        }
        if status.is_none() {
            processes::end_all(self.process_id());
        }
        let term_id = self.term_id;
        // Waits for the shell, which has ended.
        drop(self);
        // One that a signal has ended has no code.
        let code = status.and_then(|status| status.code());
        core_rpc.terminal_process_stopped(term_id, code);
    }

    /// Reads what is there now and passes it on. How much it was and whether nobody can print any
    /// more, `None` when it cannot be read.
    fn read_some(
        &mut self,
        core_rpc: &CoreRpcHandler,
        buffer: &mut [u8],
    ) -> Option<(usize, bool)> {
        match read(self.pty.reader(), buffer) {
            Ok((0, is_end)) => Some((0, is_end)),
            Ok((length, _)) => {
                core_rpc.update_terminal(self.term_id, buffer[..length].to_vec());
                Some((length, false))
            }
            Err(err) => {
                // The end of the shell comes as an event of its own.
                tracing::debug!(
                    "reading the terminal {:?} failed: {err:?}",
                    self.term_id
                );
                None
            }
        }
    }

    /// Returns how the shell ended, `None` when it still runs and is to be ended.
    fn serve(&mut self, core_rpc: &CoreRpcHandler) -> Option<ExitStatus> {
        let mut input = Input::default();
        let mut buffer = vec![0u8; READ_BUFFER_SIZE];
        // The output that the reader is not done with.
        let mut ahead = 0;
        // Nobody can print any more, though the shell runs.
        let mut has_hung_up = false;

        let mut interest = Event::readable(0);
        #[expect(
            unsafe_code,
            reason = "alacritty_terminal has only this unsafe call to hand the file of its \
                      terminal to a poller, which holds the bare file until it is taken back"
        )]
        // SAFETY: the file is deregistered before it is closed, see `run`.
        let registered =
            unsafe { self.pty.register(&self.poller, interest, PollMode::Level) };
        if let Err(err) = registered {
            tracing::error!(
                "the terminal {:?} does not run, its PTY could not be \
                 registered: {err:?}",
                self.term_id
            );
            return None;
        }

        let mut events = polling::Events::with_capacity(
            NonZeroUsize::new(16).expect("16 is not zero"),
        );
        loop {
            events.clear();
            if let Err(err) = self.poller.wait(&mut events, None) {
                if err.kind() == ErrorKind::Interrupted {
                    continue;
                }
                tracing::error!(
                    "the terminal {:?} ends, waiting for its events failed: {err:?}",
                    self.term_id
                );
                return None;
            }

            while let Ok(message) = self.rx.try_recv() {
                match message {
                    Message::Input(bytes) => input.push(bytes),
                    Message::Resize {
                        width,
                        height,
                        cell,
                    } => {
                        self.resize(window_size(width, height), cell);
                    }
                    Message::Took(bytes) => ahead -= bytes.min(ahead),
                    Message::Close => return None,
                }
            }

            for event in events.iter() {
                match event.key {
                    PTY_CHILD_EVENT_TOKEN => {
                        let ended = self.pty.next_child_event();
                        if let Some(tty::ChildEvent::Exited(status)) = ended {
                            self.read_rest(core_rpc, &mut buffer);
                            return Some(status.unwrap_or_default());
                        }
                    }
                    PTY_READ_WRITE_TOKEN => {
                        if event.readable && ahead < LIMIT {
                            match self.read_some(core_rpc, &mut buffer) {
                                Some((length, is_end)) => {
                                    ahead += length;
                                    has_hung_up |= is_end;
                                }
                                None => has_hung_up = true,
                            }
                        }
                        if event.writable
                            && let Err(err) = input.write(self.pty.writer())
                        {
                            // A shell that has just exited takes no more input:
                            // the system's failure or the shell's end, no bug.
                            tracing::warn!(
                                "writing to the terminal {:?} failed: {err:?}",
                                self.term_id
                            );
                            input = Input::default();
                        }
                    }
                    _ => {}
                }
            }

            let readable = ahead < LIMIT && !has_hung_up;
            let writable = !input.is_empty();
            if (readable, writable) != (interest.readable, interest.writable) {
                interest = Event::new(0, readable, writable);
                let changed =
                    self.pty.reregister(&self.poller, interest, PollMode::Level);
                if let Err(err) = changed {
                    tracing::error!(
                        "the terminal {:?} ends, its PTY could not be registered \
                         again: {err:?}",
                        self.term_id
                    );
                    return None;
                }
            }
        }
    }

    /// Reads what the shell printed before its end.
    fn read_rest(&mut self, core_rpc: &CoreRpcHandler, buffer: &mut [u8]) {
        let mut rest = REST;
        while rest > 0 {
            match read(self.pty.reader(), buffer) {
                Ok((0, _)) => return,
                Ok((length, _)) => {
                    rest = rest.saturating_sub(length);
                    let bytes = buffer[..length].to_vec();
                    core_rpc.update_terminal(self.term_id, bytes);
                }
                Err(err) => {
                    tracing::debug!(
                        "the terminal {:?} has nothing more: {err:?}",
                        self.term_id
                    );
                    return;
                }
            }
        }
    }

    /// Not by `OnResize` of the library, which ends the whole application when it fails.
    fn resize(&self, size: WindowSize, cell: (u16, u16)) {
        let size = Winsize {
            ws_row: size.num_lines,
            ws_col: size.num_cols,
            ws_xpixel: size.num_cols.saturating_mul(cell.0),
            ws_ypixel: size.num_lines.saturating_mul(cell.1),
        };
        if let Err(error) = tcsetwinsize(self.pty.file(), size) {
            tracing::warn!(
                "the terminal {:?} keeps its size: {error}",
                self.term_id
            );
        }
    }
}

/// Reads as much as there is, up to the size of the buffer: the system hands it out in small pieces.
/// Returns the length and whether it is the end.
fn read(file: &mut File, buffer: &mut [u8]) -> io::Result<(usize, bool)> {
    let mut length = 0;
    while length < buffer.len() {
        match file.read(&mut buffer[length..]) {
            Ok(0) => return Ok((length, true)),
            Ok(more) => length += more,
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) if err.kind() == ErrorKind::WouldBlock => break,
            // What was read before it is not lost, the error comes again.
            Err(_) if length > 0 => break,
            Err(err) => return Err(err),
        }
    }
    Ok((length, false))
}

/// What waits until the shell takes it.
#[derive(Default)]
struct Input {
    waiting: VecDeque<Vec<u8>>,
    /// How much of the first one is written.
    written: usize,
}

impl Input {
    fn push(&mut self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            self.waiting.push_back(bytes);
        }
    }

    fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    fn write(&mut self, to: &mut impl Write) -> io::Result<()> {
        while let Some(first) = self.waiting.front() {
            match to.write(&first[self.written..]) {
                Ok(0) => return Ok(()),
                Ok(length) => self.written += length,
                Err(err) if err.kind() == ErrorKind::Interrupted => {}
                Err(err) if err.kind() == ErrorKind::WouldBlock => return Ok(()),
                Err(err) => return Err(err),
            }
            if self.written >= first.len() {
                self.waiting.pop_front();
                self.written = 0;
            }
        }
        Ok(())
    }
}

fn window_size(width: usize, height: usize) -> WindowSize {
    let small = |number: usize| u16::try_from(number).unwrap_or(u16::MAX);
    WindowSize {
        num_lines: small(height),
        num_cols: small(width),
        cell_width: 0,
        cell_height: 0,
    }
}

fn working_directory(profile: &TerminalProfile) -> Option<PathBuf> {
    if let Some(cwd) = &profile.workdir {
        match cwd.to_file_path() {
            Ok(cwd) => {
                if cwd.exists() {
                    return Some(cwd);
                }
                tracing::warn!(
                    "the working folder {cwd:?} of the terminal's profile is \
                     not there, the home folder is used"
                );
            }
            // The error carries nothing.
            Err(()) => {
                tracing::warn!(
                    "the working folder {cwd} of the terminal's profile is no \
                     path of this computer, the home folder is used"
                );
            }
        }
    }
    BaseDirs::new().map(|d| PathBuf::from(d.home_dir()))
}

/// What the shell gets over the environment of Aigent. It is given to it alone, the environment of the
/// whole application stays as it is.
fn environment(profile: HashMap<String, String>) -> HashMap<String, String> {
    let mut environment = HashMap::from([
        // Every system knows it, that of Alacritty would be missing on a server.
        ("TERM".to_string(), "xterm-256color".to_string()),
        ("COLORTERM".into(), "truecolor".into()),
        // Without it a start from Terminal would leave its name here, for which the system has
        // rules of its own in `/etc/zshrc`.
        ("TERM_PROGRAM".into(), "Aigent".into()),
    ]);
    let has_locale = ["LC_ALL", "LC_CTYPE", "LANG"].iter().any(|name| {
        profile.get(*name).is_some_and(|value| !value.is_empty())
            || env::var_os(name).is_some_and(|value| !value.is_empty())
    });
    if !has_locale {
        environment.insert("LANG".into(), locale());
    }
    environment.extend(profile);
    environment
}

/// The locale of the user. A language and a country that do not belong together have none, and the
/// shell would then not know UTF-8.
fn locale() -> String {
    let locale = locale_config::Locale::global_default().to_string();
    let locale = locale.split(',').next().unwrap_or_default();
    let locale = format!("{}.UTF-8", locale.replace('-', "_"));
    if Path::new("/usr/share/locale").join(&locale).is_dir() {
        locale
    } else {
        "en_US.UTF-8".to_string()
    }
}
