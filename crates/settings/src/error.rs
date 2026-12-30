use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::Problem;

/// Why a file of the user was not read or written.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// A change of it could take away what the user has written, so nothing was done.
    #[error("{} has a mistake, so nothing was written to it: {problem}", .path.display())]
    Broken {
        /// The file.
        path: PathBuf,
        /// What is wrong.
        problem: Problem,
    },
    /// The file is there and cannot be read.
    #[error("{} cannot be read", .path.display())]
    Unreadable {
        /// The file.
        path: PathBuf,
        /// What the disk says.
        source: Arc<io::Error>,
    },
    /// The file cannot be written.
    #[error("{} cannot be written", .path.display())]
    Unwritable {
        /// The file.
        path: PathBuf,
        /// What the disk says.
        source: Arc<io::Error>,
    },
}

impl diagnostics::Failure for Error {
    fn is_refusal(&self) -> bool {
        matches!(self, Self::Broken { .. })
    }
}

impl Error {
    pub(crate) fn unreadable(path: &Path, source: io::Error) -> Self {
        Self::Unreadable {
            path: path.to_path_buf(),
            source: Arc::new(source),
        }
    }

    pub(crate) fn unwritable(path: &Path, source: io::Error) -> Self {
        Self::Unwritable {
            path: path.to_path_buf(),
            source: Arc::new(source),
        }
    }
}
