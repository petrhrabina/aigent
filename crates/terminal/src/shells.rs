//! What a terminal needs of the system: a program, what is told to it and what it says.

use std::path::PathBuf;
use std::sync::Arc;

use futures::channel::mpsc::UnboundedReceiver;

/// How many characters fit in a terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    /// In one line.
    pub columns: usize,
    /// From the top to the bottom.
    pub lines: usize,
}

/// A program with its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    /// Its path, or a name that is looked for in `PATH`.
    pub path: String,
    /// What it is started with.
    pub arguments: Vec<String>,
}

/// What is to run in a new terminal.
#[derive(Clone, Debug)]
pub struct Start {
    /// The main folder or the worktree it belongs to.
    pub cwd: PathBuf,
    /// Where the shell begins, in `cwd` when this one is gone. A task runs in `cwd`.
    pub folder: PathBuf,
    /// The task of the Taskfile that runs there instead of a shell.
    pub task: Option<String>,
    /// The shell that the user has chosen. `None` is their login shell.
    pub shell: Option<Program>,
    /// The place it has on the screen.
    pub size: Size,
}

/// A terminal that has just started.
pub struct Opened {
    /// Its program.
    pub process: Arc<dyn Process>,
    /// What it prints and its end, which is the last. Without an end it was lost.
    pub output: UnboundedReceiver<Output>,
}

/// What comes from a terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    /// What the program has printed.
    Bytes(Vec<u8>),
    /// The program has ended with this code, `None` is by a signal.
    Ended(Option<i32>),
    /// It did not start, with the reason.
    Failed(String),
}

/// Starts the programs of terminals.
pub trait Shells: Send + Sync {
    /// Starts a terminal. It waits for the system, so it belongs to a background thread.
    ///
    /// # Errors
    ///
    /// [`Error::NoFolder`] when the folder is gone, [`Error::NotOpened`] when there is nobody to run
    /// it. That the program itself did not start comes as [`Output::Failed`].
    fn open(&self, start: &Start) -> Result<Opened, Error>;
}

/// The program of a terminal. When the last one who holds this drops it, all that runs in the
/// terminal ends.
///
/// The calls never wait, so they are made on the thread of the window, in the order of what the user
/// does. A program that has ended ignores them.
pub trait Process: Send + Sync {
    /// What the user has typed, as the keys are said to a terminal.
    fn write(&self, text: String);

    /// The terminal has another size.
    fn resize(&self, size: Size);

    /// The reader is done with that many bytes of the output. A program whose output is far ahead of
    /// its reader waits, so all of it has to be told.
    fn took(&self, bytes: usize);

    /// The name of the program that would be lost with the terminal. `None` for a shell that waits for
    /// a command.
    fn running(&self) -> Option<String>;

    /// Where the shell is now. `None` when it is not known.
    fn folder(&self) -> Option<PathBuf>;
}

/// Why a terminal was not opened.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// The folder it belongs to is gone.
    #[error("The folder {} does not exist", .0.display())]
    NoFolder(PathBuf),
    /// There is nobody to run it.
    #[error("The terminal cannot be opened")]
    NotOpened(#[source] root::Error),
}

impl diagnostics::Failure for Error {}
