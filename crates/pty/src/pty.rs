//! The programs of the terminals, each over a pseudoterminal of the system. One thread reads what the
//! program prints, one writes what the user types, and one waits for its end.
//!
//! The one who gets the output says how much of it is done with ([`Terminal::took`]). When it is far
//! behind, nothing more is read, so the program waits in its `write` as in any other terminal: a fast
//! output fills no memory, and `ctrl-c` is not behind all of it.

mod flow;
mod processes;

use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use filedescriptor::FileDescriptor;
use parking_lot::Mutex;
use portable_pty::{
    Child, CommandBuilder, MasterPty, NativePtySystem, PtySize, PtySystem,
};
use rustix::termios::{InputModes, OptionalActions, tcgetattr, tcsetattr};

use crate::flow::Flow;

pub use processes::{folder_of, running_in};

/// How much is read at once.
const READ_BUFFER_SIZE: usize = 0x1_0000;

/// How long the last output is waited for after the end of the program. The system closes the terminal
/// with it, so it is there at once.
const REST: Duration = Duration::from_millis(500);

/// How many characters fit in a terminal, and how big one of them is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    /// In one line.
    pub columns: u16,
    /// From the top to the bottom.
    pub lines: u16,
    /// The width of one cell in the pixels of the display, by which programs draw pictures. Zero when it
    /// is not known.
    pub cell_width: u16,
    /// The height of one cell in the pixels of the display.
    pub cell_height: u16,
}

impl From<Size> for PtySize {
    /// The system wants the pixels of the whole terminal.
    fn from(size: Size) -> Self {
        Self {
            rows: size.lines,
            cols: size.columns,
            pixel_width: size.columns.saturating_mul(size.cell_width),
            pixel_height: size.lines.saturating_mul(size.cell_height),
        }
    }
}

/// What runs in a terminal.
#[derive(Clone, Debug)]
pub struct Program {
    /// Its path, or a name that is looked for in `PATH`.
    pub path: String,
    pub arguments: Vec<String>,
    /// Where it starts. When the folder is not there, it is the home one.
    pub folder: PathBuf,
    /// What it has over the environment of Aigent. The environment of the whole application stays as it is.
    pub environment: HashMap<OsString, OsString>,
}

/// What comes from a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    /// What it has printed.
    Bytes(Vec<u8>),
    /// It has ended with this code, `None` is by a signal. This is the last.
    Ended(Option<i32>),
}

/// A program that runs in a terminal. All that runs there ends when this is dropped.
pub struct Terminal {
    pid: u32,
    flow: Arc<Flow>,
    input: Sender<Vec<u8>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
}

impl Terminal {
    /// Starts the program. `tell` gets what comes from it, on other threads.
    ///
    /// # Errors
    ///
    /// Fails when the system has no terminal to give or the program does not start.
    pub fn start(
        program: &Program,
        size: Size,
        tell: impl Fn(Output) + Send + 'static,
    ) -> Result<Self> {
        let pair = NativePtySystem::default().openpty(size.into())?;
        write_in_utf8(&*pair.master)?;
        let reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;
        let child = pair.slave.spawn_command(command(program))?;
        // Only the program has this end, so that its end is seen.
        drop(pair.slave);

        let flow = Arc::new(Flow::default());
        let (input, typed) = unbounded();
        let terminal = Self {
            pid: child.process_id().context("the program has no number")?,
            flow: flow.clone(),
            input,
            master: Mutex::new(pair.master),
        };
        let tell = Arc::new(Mutex::new(Some(tell)));
        let (is_read, all_read) = bounded(1);
        let (flow_of_reader, teller) = (flow.clone(), tell.clone());
        spawn("terminal-output", move || {
            read(reader, &flow_of_reader, &teller);
            // Who waits for it can have given up.
            if is_read.send(()).is_err() {
                tracing::debug!("the rest of an output came too late");
            }
        })?;
        let flow_of_writer = flow.clone();
        spawn("terminal-input", move || {
            write(writer, &typed, &flow_of_writer);
        })?;
        spawn("terminal-end", move || {
            wait(child, &flow, &all_read, &tell);
        })?;
        Ok(terminal)
    }

    /// The number of its process, `None` after its end: it can belong to another one then.
    #[must_use]
    pub fn process_id(&self) -> Option<u32> {
        (!self.flow.has_ended()).then_some(self.pid)
    }

    /// Writes to the program, once it takes what was written before.
    pub fn write(&self, bytes: Vec<u8>) {
        if self.input.send(bytes).is_err() {
            tracing::debug!("a program that takes no input is told something");
        }
    }

    /// The reader is done with that many bytes of the output.
    pub fn took(&self, bytes: usize) {
        self.flow.took(bytes);
    }

    pub fn resize(&self, size: Size) {
        if let Err(error) = self.master.lock().resize(size.into()) {
            tracing::warn!("a terminal keeps its size: {error:#}");
        }
    }
}

impl Drop for Terminal {
    /// Never waits: the processes have some time for their own end.
    fn drop(&mut self) {
        self.flow.open();
        let Some(pid) = self.process_id() else {
            return;
        };
        let ended = spawn("terminal-close", move || processes::end_all(pid));
        if let Err(error) = ended {
            tracing::error!(
                "a terminal is closed by the one who left it: {error:#}"
            );
            processes::end_all(pid);
        }
    }
}

type Teller<T> = Mutex<Option<T>>;

fn spawn(name: &str, run: impl FnOnce() + Send + 'static) -> Result<()> {
    let thread = thread::Builder::new().name(name.into());
    thread
        .spawn(run)
        .context("the system gives no thread for a terminal")?;
    Ok(())
}

/// Passes on what the program prints, until nobody can print any more.
fn read<T: Fn(Output)>(
    mut from: Box<dyn Read + Send>,
    flow: &Flow,
    teller: &Teller<T>,
) {
    let mut buffer = vec![0; READ_BUFFER_SIZE];
    loop {
        flow.wait_for_place();
        match from.read(&mut buffer) {
            Ok(0) => return,
            Ok(length) => {
                flow.came(length);
                match &*teller.lock() {
                    Some(tell) => tell(Output::Bytes(buffer[..length].to_vec())),
                    // The end was told already.
                    None => return,
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => {
                // The end of the program is told by the one who waits for it.
                tracing::debug!("reading a terminal has failed: {error}");
                return;
            }
        }
    }
}

fn write(mut to: Box<dyn Write + Send>, typed: &Receiver<Vec<u8>>, flow: &Flow) {
    for bytes in typed {
        if let Err(error) = to.write_all(&bytes) {
            // A program that has just ended takes no more.
            tracing::debug!("writing to a terminal has failed: {error}");
            break;
        }
    }
    // The writer ends the line with its own end, which would run a command that is only half written.
    flow.wait_for_end();
}

fn wait<T: Fn(Output)>(
    mut child: Box<dyn Child + Send + Sync>,
    flow: &Flow,
    all_read: &Receiver<()>,
    teller: &Teller<T>,
) {
    let ended = child.wait();
    // A shell that is told to end does it by itself, with a code that says nothing.
    let code = match ended {
        Ok(status) if status.signal().is_some() || flow.is_open() => None,
        Ok(status) => Some(status.exit_code().cast_signed()),
        Err(error) => {
            tracing::error!("the end of a program is not known: {error}");
            None
        }
    };
    flow.end();
    if all_read.recv_timeout(REST).is_err() {
        tracing::debug!("something still holds the terminal of a program");
    }
    if let Some(tell) = teller.lock().take() {
        tell(Output::Ended(code));
    }
}

/// So that the system deletes a whole letter when a program lets it edit the line.
fn write_in_utf8(master: &dyn MasterPty) -> Result<()> {
    let file = master.as_raw_fd().context("the terminal has no file")?;
    let file = FileDescriptor::dup(&file)?;
    let mut modes = tcgetattr(&file)?;
    modes.input_modes.insert(InputModes::IUTF8);
    tcsetattr(&file, OptionalActions::Now, &modes)?;
    Ok(())
}

fn command(program: &Program) -> CommandBuilder {
    let mut command = CommandBuilder::new(&program.path);
    command.args(&program.arguments);
    command.cwd(&program.folder);
    for (name, value) in environment(&program.environment) {
        command.env(name, value);
    }
    command
}

fn environment(own: &HashMap<OsString, OsString>) -> HashMap<OsString, OsString> {
    let mut environment: HashMap<OsString, OsString> = HashMap::from([
        // Every system knows it, one of a certain terminal would be missing on a server.
        ("TERM".into(), "xterm-256color".into()),
        ("COLORTERM".into(), "truecolor".into()),
        // Without it a start from Terminal would leave its name here, for which the system has
        // rules of its own in `/etc/zshrc`.
        ("TERM_PROGRAM".into(), "Aigent".into()),
    ]);
    let has_locale = ["LC_ALL", "LC_CTYPE", "LANG"].iter().any(|name| {
        let own = own.get(&OsString::from(name));
        own.is_some_and(|value| !value.is_empty())
            || env::var_os(name).is_some_and(|value| !value.is_empty())
    });
    if !has_locale {
        environment.insert("LANG".into(), locale().into());
    }
    environment.extend(own.clone());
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
