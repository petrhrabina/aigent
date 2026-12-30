use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use crate::WorkspaceId;

/// Why the list of workspaces is not as it was asked for.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// It was removed meanwhile.
    #[error("The workspace {0} does not exist")]
    Unknown(WorkspaceId),
    /// Nothing was left of the name.
    #[error("A workspace needs a name")]
    NoName,
    /// There is no such folder on the disk.
    #[error("The folder {} does not exist", .0.display())]
    Missing(PathBuf),
    /// The folder cannot be looked at.
    #[error("The folder {} cannot be read", .folder.display())]
    Folder {
        /// Which one.
        folder: PathBuf,
        /// Why.
        source: Arc<io::Error>,
    },
    /// Something else than a folder is there.
    #[error("{} is not a folder", .0.display())]
    NotFolder(PathBuf),
    /// Its path cannot be kept, as it is not in UTF-8 or is not a full one.
    #[error("The path {} cannot be kept, it has to be a full one in UTF-8", .0.display())]
    Path(PathBuf),
    /// It is in the list.
    #[error("The folder {} is a workspace already", .0.display())]
    Known(PathBuf),
    /// The list is shorter.
    #[error("The workspace cannot be at the index {to}, there are {count}")]
    Outside {
        /// Where it was to be.
        to: usize,
        /// The length of the list.
        count: usize,
    },
    /// The list cannot be read or written.
    #[error(transparent)]
    Database(#[from] db::Error),
}

impl diagnostics::Failure for Error {
    fn is_refusal(&self) -> bool {
        !matches!(self, Self::Folder { .. } | Self::Database(_))
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.into())
    }
}
