//! An open terminal: its emulator, the program in it, and how it ended. It lives as long as its tab,
//! whether it is seen or not.
//!
//! ```text
//! Output ──▶ the emulator on its thread ── Frame ──▶ Terminal ◀── the view draws it
//!                  ▲                                    │
//!                  └──────────── Command ───────────────┘
//! ```
//!
//! The emulator gives another frame only when the last one was drawn ([`Command::Drawn`]). One that nobody
//! sees reads its output and nothing more.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
#[cfg(feature = "test-support")]
use futures::FutureExt;
use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use gpui_kit::{AppContext as _, Context, EventEmitter, Task, WeakEntity};
use libghostty_vt::key;

use crate::emulator::{self, Command, Event, Setup};
use crate::frame::Frame;
use crate::options::Options;
use crate::{Opened, Process, Size};

/// The size until the terminal is on the screen.
const SIZE: Size = Size {
    columns: 80,
    lines: 24,
    cell_width: 0,
    cell_height: 0,
};

/// How far a terminal is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// It waits for its place on the screen, by which it gets its size, and for its process.
    Starting,
    /// Its program runs.
    Running,
    /// With the code of the program, `None` is by a signal.
    Ended(Option<i32>),
    /// It did not start, or it was lost, with the reason.
    Failed(String),
}

/// What has happened in a terminal. Another name of it is only a `notify`.
#[derive(Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    /// There is another frame. It is no `notify`: only who shows the screen has to be drawn.
    ScreenChanged,
    /// The phase is one of the last two.
    Ended,
    /// The program rang.
    BellRang,
    /// A command of the shell has ended, or the task that runs here instead of one. A shell that does
    /// not mark its commands says nothing.
    CommandEnded {
        /// `None` when it is not known, or after a signal.
        code: Option<i32>,
        /// How long it ran.
        took: Duration,
    },
    /// The program wants the user to be told this, wherever they are. The texts are its own, so they
    /// can be anything.
    NotificationAsked {
        /// Can be empty.
        title: String,
        /// The text.
        body: String,
    },
    /// The user or the program has copied this text.
    TextCopied(String),
    /// This text was not pasted, as it can run a command by itself.
    PasteHeld(String),
    /// The user has clicked on the link to this address.
    LinkClicked(String),
    /// The user has clicked on the path of a file that is on the disk.
    PathClicked {
        /// The whole one.
        path: PathBuf,
        /// The line that was written with it, from one.
        line: Option<usize>,
        /// The column that was written with it, from one.
        column: Option<usize>,
    },
    /// The selected text was made the one that is looked for.
    SelectionSearched(String),
}

/// One terminal.
pub struct Terminal {
    commands: Sender<Command>,
    /// The other end, until there is an emulator that takes it. What the user writes meanwhile waits here.
    waiting: Option<Receiver<Command>>,
    options: Arc<Options>,
    size: Option<Size>,
    process: Option<Arc<dyn Process>>,
    /// Where the shell began.
    folder: PathBuf,
    task: Option<String>,
    title: Option<String>,
    phase: Phase,
    /// When the task began, or the command of the shell that runs now.
    began: Option<Instant>,
    has_input: bool,
    frame: Option<Arc<Frame>>,
    /// Its other end goes away once nothing runs.
    has_ended: Option<oneshot::Receiver<()>>,
    /// What the emulator has said, in a test: its thread must not wake the window there, so
    /// [`Self::settle`] takes it.
    #[cfg(feature = "test-support")]
    heard: Option<mpsc::UnboundedReceiver<Event>>,
}

impl EventEmitter<TerminalEvent> for Terminal {}

impl Terminal {
    /// A shell that begins in `folder`, or a task. It has no program until [`Self::opened`].
    #[must_use]
    pub fn new(folder: PathBuf, task: Option<String>) -> Self {
        let (commands, waiting) = unbounded();
        Self {
            commands,
            waiting: Some(waiting),
            options: Arc::default(),
            size: None,
            process: None,
            folder,
            task,
            title: None,
            phase: Phase::Starting,
            began: None,
            has_input: false,
            frame: None,
            has_ended: None,
            #[cfg(feature = "test-support")]
            heard: None,
        }
    }

    /// Takes over the program that was started for it.
    pub fn opened(&mut self, opened: Opened, cx: &mut Context<Self>) {
        let Some(commands) = self.waiting.take() else {
            return tracing::error!("a terminal has a program already");
        };
        let Opened { process, output } = opened;
        let (events, mut heard) = mpsc::unbounded();
        let (ended, has_ended) = oneshot::channel();
        let started = emulator::start(Setup {
            options: self.options.clone(),
            size: self.size.unwrap_or(SIZE),
            // So that the end of the program is up to the entity.
            process: Arc::downgrade(&process),
            folder: self.folder.clone(),
            output,
            commands,
            events,
            ended,
        });
        if let Err(error) = started {
            return self.failed(format!("The system gives no thread: {error}"), cx);
        }
        self.process = Some(process);
        self.phase = Phase::Running;
        self.began = self.task.is_some().then(|| cx.background_executor().now());
        self.has_ended = Some(has_ended);
        cx.notify();
        #[cfg(feature = "test-support")]
        if cx.is_test() {
            self.heard = Some(heard);
            return;
        }
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            while let Some(event) = heard.next().await {
                if this.update(cx, |this, cx| this.take(event, cx)).is_err() {
                    // The terminal was closed.
                    return;
                }
            }
        })
        .detach();
    }

    fn take(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::ScreenChanged(frame) => {
                self.frame = Some(Arc::from(frame));
                cx.emit(TerminalEvent::ScreenChanged);
            }
            Event::TitleChanged(title) => {
                let title = Some(title).filter(|it| !it.trim().is_empty());
                if self.title != title {
                    self.title = title;
                    cx.notify();
                }
            }
            Event::BellRang => cx.emit(TerminalEvent::BellRang),
            // A shell inside of a task marks its commands too.
            Event::CommandStarted | Event::CommandEnded(_)
                if self.task.is_some() => {}
            Event::CommandStarted => {
                self.began = Some(cx.background_executor().now());
            }
            Event::CommandEnded(code) => self.command_ended(code, cx),
            Event::NotificationAsked { title, body } => {
                cx.emit(TerminalEvent::NotificationAsked { title, body });
            }
            Event::TextCopied(text) => cx.emit(TerminalEvent::TextCopied(text)),
            Event::PasteHeld(text) => cx.emit(TerminalEvent::PasteHeld(text)),
            Event::LinkClicked(address) => {
                cx.emit(TerminalEvent::LinkClicked(address));
            }
            Event::PathClicked(place) => cx.emit(TerminalEvent::PathClicked {
                path: place.path,
                line: place.line,
                column: place.column,
            }),
            Event::SelectionSearched(text) => {
                cx.emit(TerminalEvent::SelectionSearched(text));
            }
            // The end of one that was closed is no news.
            Event::Ended(_) | Event::Failed(_) if self.process.is_none() => {}
            Event::Ended(code) => {
                if self.task.is_some() {
                    self.command_ended(code, cx);
                }
                self.end(Phase::Ended(code), cx);
            }
            Event::Failed(reason) => self.end(Phase::Failed(reason), cx),
        }
    }

    fn command_ended(&mut self, code: Option<i32>, cx: &mut Context<Self>) {
        if let Some(began) = self.began.take() {
            let took = cx.background_executor().now() - began;
            cx.emit(TerminalEvent::CommandEnded { code, took });
        }
    }

    fn end(&mut self, phase: Phase, cx: &mut Context<Self>) {
        self.phase = phase;
        cx.emit(TerminalEvent::Ended);
        cx.notify();
    }

    /// It could not be started.
    pub fn failed(&mut self, reason: String, cx: &mut Context<Self>) {
        self.waiting = None;
        self.end(Phase::Failed(reason), cx);
    }

    /// Ends the program. The task is done once nothing of it runs.
    pub fn close(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.process = None;
        let Some(has_ended) = self.has_ended.take() else {
            return Task::ready(());
        };
        let end = async move {
            // Nothing is ever sent, the other end only goes away.
            if has_ended.await.is_ok() {
                tracing::error!("the end of a terminal was sent");
            }
        };
        #[cfg(feature = "test-support")]
        if cx.is_test() {
            // The thread of the emulator must not wake the window in a test, so this waits for it.
            futures::executor::block_on(end);
            return Task::ready(());
        }
        cx.background_spawn(end)
    }

    // What it is

    /// How far it is.
    #[must_use]
    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    /// The task that runs in it instead of a shell.
    #[must_use]
    pub fn task(&self) -> Option<&str> {
        self.task.as_deref()
    }

    /// The name that the program has given to it.
    #[must_use]
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Whether the user has written anything to it.
    #[must_use]
    pub fn has_input(&self) -> bool {
        self.has_input
    }

    /// Where the shell is now, after its end where it began.
    #[must_use]
    pub fn folder(&self) -> PathBuf {
        let now = self.process.as_ref().and_then(|it| it.folder());
        now.unwrap_or_else(|| self.folder.clone())
    }

    /// The program that would be lost with it.
    #[must_use]
    pub fn running(&self) -> Option<String> {
        self.process.as_ref()?.running()
    }

    /// The last screen that the emulator has given, `None` before the first one. While nobody draws it,
    /// it is an old one.
    #[must_use]
    pub fn frame(&self) -> Option<&Arc<Frame>> {
        self.frame.as_ref()
    }

    /// Its look and behaviour.
    #[must_use]
    pub fn options(&self) -> &Arc<Options> {
        &self.options
    }

    /// `None` until it has its place on the screen.
    #[must_use]
    pub fn size(&self) -> Option<Size> {
        self.size
    }

    // What the user does with it

    /// Returns whether it is the first size, for which the start waits.
    pub fn resize(&mut self, size: Size) -> bool {
        if self.size == Some(size) {
            return false;
        }
        let is_first = self.size.replace(size).is_none();
        if !is_first {
            self.tell(Command::Resize(size));
        }
        is_first
    }

    /// Gives it another look and behaviour.
    pub fn configure(&mut self, options: Options) {
        if *self.options == options {
            return;
        }
        self.options = Arc::new(options);
        // The emulator starts with them.
        if self.waiting.is_none() {
            self.tell(Command::Configure(self.options.clone()));
        }
    }

    /// Writes a text to the program as it is.
    pub fn write(&mut self, text: &str) {
        self.tell(Command::Write(text.as_bytes().to_vec()));
    }

    /// Hands a command to the emulator. One without a program keeps it until there is one.
    pub fn tell(&mut self, command: Command) {
        self.has_input |= match &command {
            Command::Key(input) => input.action != key::Action::Release,
            Command::Write(_) | Command::Paste { .. } => true,
            _ => false,
        };
        if self.commands.send(command).is_err() {
            tracing::debug!("a terminal that does not run is told something");
        }
    }

    /// Waits until the emulator has done all that it was told and has read the output, so that a test can
    /// look at what came of it.
    #[cfg(feature = "test-support")]
    pub fn settle(&mut self, cx: &mut Context<Self>) {
        if self.waiting.is_some() {
            return;
        }
        let (done, wait) = crossbeam_channel::bounded::<()>(0);
        // An emulator that has ended has nothing to do, and the sender goes away in any case.
        let is_told = self.commands.send(Command::Settle(done)).is_ok();
        if is_told && wait.recv().is_ok() {
            tracing::error!("an emulator has sent something");
        }
        self.take_news(cx);
    }

    /// Takes what the emulator has said so far, and does not wait for what it still does. A program
    /// that never stops printing holds [`Self::settle`] up for as long as it prints.
    #[cfg(feature = "test-support")]
    pub fn take_news(&mut self, cx: &mut Context<Self>) {
        let heard = self.heard.as_mut().map(|heard| {
            let next = || heard.next().now_or_never().flatten();
            std::iter::from_fn(next).collect::<Vec<_>>()
        });
        for event in heard.unwrap_or_default() {
            self.take(event, cx);
        }
    }
}
