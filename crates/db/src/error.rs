use std::io;
use std::path::PathBuf;
use std::sync::Arc;

/// Why work with the database did not succeed.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// The file cannot be used.
    #[error("The database {} could not be opened", .path.display())]
    NotOpened {
        /// The file.
        path: PathBuf,
        /// Why.
        source: Box<Error>,
    },
    /// A newer application has made it. Nothing was changed in it.
    #[error(
        "The database is of version {version} and this Aigent knows only those up to {known}. \
         A newer Aigent can open it"
    )]
    Newer {
        /// That of the file.
        version: usize,
        /// The last one that is known here.
        known: usize,
    },
    /// A step of the history would lose what other rows point to, a fault of ours.
    #[error("Step {0} of the database leaves records that point to nothing")]
    Broken(usize),
    /// SQLite has refused it.
    #[error(transparent)]
    Failed(#[from] Arc<rusqlite::Error>),
    /// Another program has written something else than JSON under a key of the state.
    #[error("What is kept under {key} is no JSON")]
    NoJson {
        /// Under which key it is.
        key: String,
        /// Why it is none.
        source: Arc<serde_json::Error>,
    },
    /// An earlier write has panicked, which is in the journal.
    #[error("The database cannot be changed until Aigent starts again")]
    Stopped,
    /// The system gave no thread.
    #[error("The database cannot be written")]
    NoThread(#[source] Arc<io::Error>),
}

impl diagnostics::Failure for Error {}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Failed(Arc::new(error))
    }
}
