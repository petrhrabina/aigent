//! A shell or a task that runs in a folder, and what is told to it.

use std::path::PathBuf;
use std::sync::Arc;

use futures::channel::mpsc::UnboundedReceiver;

/// How many characters fit in a terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalSize {
    pub columns: usize,
    pub lines: usize,
}

#[derive(Clone, Debug)]
pub struct NewTerminal {
    /// The main folder or the worktree it belongs to.
    pub cwd: PathBuf,
    /// Where the shell begins, in `cwd` when this one is gone. A task runs in `cwd`.
    pub folder: PathBuf,
    /// The task of the Taskfile that runs there instead of the shell of the user.
    pub task: Option<String>,
    pub size: TerminalSize,
}

/// A terminal that has just started.
pub struct OpenedTerminal {
    pub process: Arc<dyn TerminalProcess>,
    /// What it prints and its end, which is the last. Without an end it was lost.
    pub output: UnboundedReceiver<TerminalOutput>,
}

/// The program of a terminal. When the last one who holds this drops it, all that runs in the
/// terminal ends.
///
/// The calls never wait, so unlike those of [`crate::Backend`] they are made on the thread of the
/// window, in the order of what the user does. A program that has ended ignores them.
pub trait TerminalProcess: Send + Sync {
    /// What the user has typed, as the keys are said to a terminal.
    fn write(&self, text: String);

    fn resize(&self, size: TerminalSize);

    /// The reader is done with that many bytes of the output. A program whose output is far ahead of
    /// its reader waits, so all of it has to be told.
    fn took(&self, bytes: usize);

    /// The name of the program that would be lost with the terminal. `None` for a shell that waits for
    /// a command.
    fn running(&self) -> Option<String>;

    /// Where the shell is now. `None` when it is not known.
    fn folder(&self) -> Option<PathBuf>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalOutput {
    Bytes(Vec<u8>),
    /// The program has ended with this code, `None` is by a signal.
    Ended(Option<i32>),
    /// It did not start, with the reason.
    Failed(String),
}
