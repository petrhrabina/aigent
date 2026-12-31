use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::RpcError;

/// Why a question to the language servers has no answer.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// The copy of the document that the servers see is gone. Whether they still did what was asked is
    /// not known.
    #[error("The language server has no answer now, try it again.")]
    Ended,
    /// The question was about a text that is no more.
    #[error("The language server has no answer now, try it again.")]
    OutOfStep,
    /// Who has asked did not want to wait any longer.
    #[error("The language server has not answered in {} seconds", .0.as_secs_f32())]
    Late(Duration),
    /// The server has answered with an error.
    #[error("The language server has failed: {0}")]
    Failed(#[source] RpcError),
    /// What a server has sent before cannot be given back to it, a fault of ours.
    #[error("What a language server has sent cannot be read again")]
    Unreadable(#[source] Arc<serde_json::Error>),
    /// The server wants to edit what no window can show.
    #[error("It would change {0}, which is not a file")]
    NoFile(String),
}

impl diagnostics::Failure for Error {
    fn is_refusal(&self) -> bool {
        !matches!(self, Self::Failed(_) | Self::Unreadable(_))
    }
}

/// The copy of a document that the servers see is gone with what had it. The document has to be opened
/// again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyEnded;

/// Why the language servers of a folder cannot start.
#[derive(Clone, Debug, thiserror::Error)]
pub enum NotServed {
    /// The folder is gone or cannot be read.
    #[error("The folder {} cannot be read", .cwd.display())]
    Folder {
        /// The folder.
        cwd: PathBuf,
        /// What the disk says.
        source: Arc<io::Error>,
    },
    /// The system gave no thread.
    #[error("The language servers of {} cannot start", .cwd.display())]
    NotStarted {
        /// The folder.
        cwd: PathBuf,
        /// What the system says.
        source: Arc<io::Error>,
    },
}
