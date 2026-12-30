use std::io;
use std::path::PathBuf;
use std::sync::Arc;

/// Why files were not searched.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// The folder is gone.
    #[error("The folder {} does not exist", .0.display())]
    NoFolder(PathBuf),
    /// The files of the folder cannot be read.
    #[error("The files of {} cannot be read", .cwd.display())]
    Unreadable {
        /// The folder.
        cwd: PathBuf,
        /// Why.
        source: Arc<io::Error>,
    },
    /// Nothing can show the name of the file, so it is not in the list.
    #[error("{} is left out, its name is no text", .0.display())]
    NameNotText(PathBuf),
}

impl diagnostics::Failure for Error {}
