use std::io::ErrorKind;
use std::path::PathBuf;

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
        source: root::Error,
    },
    /// Nothing can show the name of the file, so it is not in the list.
    #[error("{} is left out, its name is no text", .0.display())]
    NameNotText(PathBuf),
}

impl diagnostics::Failure for Error {}

impl Error {
    /// The proxy has not done it in the folder `cwd`.
    pub(crate) fn of_answer(cwd: &std::path::Path, error: root::Error) -> Self {
        let cwd = cwd.to_path_buf();
        match error {
            root::Error::Folder { source, .. }
                if source.kind() == ErrorKind::NotFound =>
            {
                Self::NoFolder(cwd)
            }
            source => Self::Unreadable { cwd, source },
        }
    }
}
