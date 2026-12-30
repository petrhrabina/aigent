use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rpc::RpcError;

/// Why there is no answer from the proxy of a folder.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// The folder is gone or cannot be read, so it gets no proxy.
    #[error("the folder {} cannot be read", .cwd.display())]
    Folder {
        /// The folder.
        cwd: PathBuf,
        /// What the disk says.
        source: Arc<io::Error>,
    },
    /// The system gave no thread.
    #[error("the proxy of {} cannot start", .cwd.display())]
    NotStarted {
        /// The folder.
        cwd: PathBuf,
        /// What the system says.
        source: Arc<io::Error>,
    },
    /// Its thread has panicked, which is in the journal, or was told to end.
    #[error("the proxy of the folder has ended")]
    Ended,
    /// It did not answer in this time.
    #[error("the proxy of the folder has not answered in {0:?}")]
    Late(Duration),
    /// It has answered with an error.
    #[error("{}", .0.message)]
    Refused(RpcError),
    /// Its answer is one to another question, a fault of ours.
    #[error("the proxy of the folder gave an answer to another question")]
    Unexpected,
}
