use std::io;
use std::sync::Arc;

/// Why the tasks are not known.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// The user has not the program that lists and runs them.
    #[error("The tasks of the Taskfile need the program `task` (taskfile.dev)")]
    NoProgram,
    /// The program has refused the file, or it cannot be asked.
    #[error("The tasks of the Taskfile cannot be read")]
    Unreadable(#[source] Arc<io::Error>),
}

impl diagnostics::Failure for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Unreadable(Arc::new(error))
    }
}
