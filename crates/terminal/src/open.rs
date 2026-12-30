//! An open terminal: the screen, the program in it, and how it ended. It lives as long as its tab,
//! whether it is seen or not.
//!
//! ```text
//! Output ──▶ a background task ──▶ RawTerminal ◀── the view draws it
//!                  │
//!                  └── "there is something new", at most once until it is taken
//! ```

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use alacritty_terminal::grid::Scroll;
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::term::TermMode;
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::future::{Either, select};
use gpui_kit::{
    AppContext as _, BackgroundExecutor, Context, EventEmitter, Task, WeakEntity,
};
use parking_lot::{Mutex, MutexGuard};

use crate::raw::{RawTerminal, Shared, Spot, Wish};
use crate::{Opened, Output, Process, Size};

/// The size until the terminal is on the screen.
const SIZE: Size = Size {
    columns: 80,
    lines: 24,
};

/// How long a program may hold its drawing back.
const HOLD: Duration = Duration::from_millis(150);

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

/// What a terminal says. Another name of it is only a `notify`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    /// The screen is another. It is no `notify`: only who shows the screen has to be drawn.
    Screen,
    /// The phase is one of the last two.
    Ended,
}

/// One terminal.
pub struct Terminal {
    raw: Shared,
    size: Option<Size>,
    process: Option<Arc<dyn Process>>,
    /// Where the shell began.
    folder: PathBuf,
    task: Option<String>,
    title: Option<String>,
    phase: Phase,
    /// What the user has written before the program was there.
    early: String,
    has_input: bool,
    reading: Option<Task<()>>,
}

impl EventEmitter<TerminalEvent> for Terminal {}

/// What the background task tells the entity.
enum Told {
    Screen,
    Title(Option<String>),
    End(Phase),
}

impl Terminal {
    /// A shell that begins in `folder`, or a task. It has no program until [`Self::opened`].
    #[must_use]
    pub fn new(folder: PathBuf, task: Option<String>) -> Self {
        Self {
            raw: Arc::new(Mutex::new(RawTerminal::new(SIZE))),
            size: None,
            process: None,
            folder,
            task,
            title: None,
            phase: Phase::Starting,
            early: String::new(),
            has_input: false,
            reading: None,
        }
    }

    /// Takes over the program that was started for it.
    pub fn opened(&mut self, opened: Opened, cx: &mut Context<Self>) {
        let Opened { process, output } = opened;
        // The size can have changed since it was asked for.
        process.resize(self.size.unwrap_or(SIZE));
        if !self.early.is_empty() {
            process.write(std::mem::take(&mut self.early));
        }
        let (teller, mut told) = unbounded();
        let is_told = Arc::new(AtomicBool::new(false));
        let reader = Reader {
            raw: self.raw.clone(),
            // So that the end of the terminal is up to the entity.
            process: Arc::downgrade(&process),
            teller,
            is_told: is_told.clone(),
            executor: cx.background_executor().clone(),
        };
        self.process = Some(process);
        self.phase = Phase::Running;
        self.reading = Some(cx.background_spawn(reader.run(output)));
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            while let Some(told) = told.next().await {
                if matches!(told, Told::Screen) {
                    is_told.store(false, Ordering::Release);
                }
                if this.update(cx, |this, cx| this.take(told, cx)).is_err() {
                    // The terminal was closed.
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn take(&mut self, told: Told, cx: &mut Context<Self>) {
        match told {
            Told::Screen => cx.emit(TerminalEvent::Screen),
            Told::Title(title) => {
                if self.title != title {
                    self.title = title;
                    cx.notify();
                }
            }
            // The end of one that was closed is no news.
            Told::End(_) if self.process.is_none() => {}
            Told::End(phase) => self.end(phase, cx),
        }
    }

    fn end(&mut self, phase: Phase, cx: &mut Context<Self>) {
        self.phase = phase;
        cx.emit(TerminalEvent::Ended);
        cx.notify();
    }

    /// It could not be started.
    pub fn failed(&mut self, reason: String, cx: &mut Context<Self>) {
        self.end(Phase::Failed(reason), cx);
    }

    /// Ends the program. The task is done once nothing of it runs.
    pub fn close(&mut self) -> Task<()> {
        self.process = None;
        self.reading.take().unwrap_or_else(|| Task::ready(()))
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

    /// The screen. It is locked while this lives, so it is not to be kept.
    pub fn screen(&self) -> MutexGuard<'_, RawTerminal> {
        self.raw.lock()
    }

    // What the user does with it

    /// Returns whether it is the first size, for which the start waits.
    pub fn resize(&mut self, size: Size) -> bool {
        if self.size == Some(size) {
            return false;
        }
        self.raw.lock().resize(size);
        if let Some(process) = &self.process {
            process.resize(size);
        }
        self.size.replace(size).is_none()
    }

    /// `None` until it has its place on the screen.
    #[must_use]
    pub fn size(&self) -> Option<Size> {
        self.size
    }

    /// Writes to the program and shows the end of the output, where it answers.
    pub fn write(&mut self, text: &str, cx: &mut Context<Self>) {
        self.has_input = true;
        self.tell(text);
        let mut raw = self.raw.lock();
        let was_scrolled = raw.term().grid().display_offset() != 0;
        raw.scroll(Scroll::Bottom);
        if raw.deselect() || was_scrolled {
            cx.emit(TerminalEvent::Screen);
        }
    }

    /// As `write`, for what is no input of the user.
    fn tell(&mut self, text: &str) {
        match (&self.process, &self.phase) {
            (Some(process), _) => process.write(text.to_string()),
            (None, Phase::Starting) => self.early.push_str(text),
            (None, _) => {}
        }
    }

    /// Writes a text from the clipboard, so that the program can tell it from typing.
    pub fn paste(&mut self, text: &str, cx: &mut Context<Self>) {
        let is_bracketed =
            self.raw.lock().mode().contains(TermMode::BRACKETED_PASTE);
        let text = if is_bracketed {
            // A mark of the end inside of it would let the rest run as commands.

            let text = text.replace(['\x1b', '\x03'], "");
            format!("\x1b[200~{text}\x1b[201~")
        } else {
            // As if each line was ended by its key.
            text.replace("\r\n", "\r").replace('\n', "\r")
        };
        self.write(&text, cx);
    }

    /// Tells a program that wants to know it that the user has come to it or has left it.
    pub fn focus_changed(&mut self, is_focused: bool) {
        if self.raw.lock().mode().contains(TermMode::FOCUS_IN_OUT) {
            self.tell(if is_focused { "\x1b[I" } else { "\x1b[O" });
        }
    }

    /// Shows another part of the history.
    pub fn scroll(&mut self, scroll: Scroll, cx: &mut Context<Self>) {
        self.raw.lock().scroll(scroll);
        cx.emit(TerminalEvent::Screen);
    }

    /// Begins a selection.
    pub fn select(
        &mut self,
        from: Spot,
        kind: SelectionType,
        cx: &mut Context<Self>,
    ) {
        self.raw.lock().select(from, kind);
        cx.emit(TerminalEvent::Screen);
    }

    /// Takes the end of the selection elsewhere.
    pub fn extend_selection(&mut self, to: Spot, cx: &mut Context<Self>) {
        self.raw.lock().extend_selection(to);
        cx.emit(TerminalEvent::Screen);
    }
}

/// Reads the output in the background.
struct Reader {
    raw: Shared,
    process: Weak<dyn Process>,
    teller: UnboundedSender<Told>,
    /// The entity knows that the screen is another and has not looked yet.
    is_told: Arc<AtomicBool>,
    executor: BackgroundExecutor,
}

impl Reader {
    async fn run(self, mut output: UnboundedReceiver<Output>) {
        let mut end =
            Phase::Failed("The part of Aigent that ran it has ended".into());
        loop {
            let is_held = self.raw.lock().is_held();
            let next = if is_held {
                match select(output.next(), self.executor.timer(HOLD)).await {
                    Either::Left((next, _)) => next,
                    Either::Right(_) => {
                        self.raw.lock().release();
                        self.changed();
                        continue;
                    }
                }
            } else {
                output.next().await
            };
            match next {
                Some(Output::Bytes(bytes)) => self.advance(&bytes),
                Some(Output::Ended(code)) => {
                    end = Phase::Ended(code);
                    break;
                }
                Some(Output::Failed(reason)) => {
                    end = Phase::Failed(reason);
                    break;
                }
                None => break,
            }
        }
        if self.raw.lock().is_held() {
            self.raw.lock().release();
            self.changed();
        }
        self.tell(Told::End(end));
    }

    fn advance(&self, bytes: &[u8]) {
        let mut raw = self.raw.lock();
        raw.advance(bytes);
        let wishes = raw.wishes();
        // The window may wait for it, and the next piece of a fast output is here at once.
        MutexGuard::unlock_fair(raw);

        // `None` after the terminal was closed, then only the end matters.
        if let Some(process) = self.process.upgrade() {
            process.took(bytes.len());
            for wish in wishes {
                match wish {
                    Wish::Write(text) => process.write(text),
                    Wish::Title(title) => self.tell(Told::Title(title)),
                }
            }
        }
        self.changed();
    }

    fn changed(&self) {
        if !self.is_told.swap(true, Ordering::AcqRel) {
            self.tell(Told::Screen);
        }
    }

    fn tell(&self, told: Told) {
        if self.teller.unbounded_send(told).is_err() {
            tracing::trace!("a closed terminal is told nothing");
        }
    }
}
