use std::error::Error as Cause;
use std::path::PathBuf;
use std::sync::Arc;

/// Why files were not read.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// It is gone.
    #[error("{} does not exist", .0.display())]
    NotFound(PathBuf),
    /// It is there and cannot be read.
    #[error("{} cannot be read", .path.display())]
    Unreadable {
        /// The file or the folder.
        path: PathBuf,
        /// Why.
        source: Arc<dyn Cause + Send + Sync>,
    },
    /// Nothing can show the name, so it is not in the listing.
    #[error("{} is left out, its name is no text", .0.display())]
    NameNotText(PathBuf),
}

impl diagnostics::Failure for Error {}

impl Error {
    /// The read of `path` has failed.
    pub fn unreadable(
        path: impl Into<PathBuf>,
        source: impl Cause + Send + Sync + 'static,
    ) -> Self {
        Self::Unreadable {
            path: path.into(),
            source: Arc::new(source),
        }
    }
}
