use std::error::Error as _;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

/// Why something cannot be done with a file.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// There is no such file, by its path.
    #[error("The file {0} does not exist")]
    NotFound(String),
    /// The folder that it would be in is gone.
    #[error("The folder {} does not exist", .0.display())]
    NoFolder(PathBuf),
    /// It is a folder, a device or a pipe.
    #[error("{0} is not a file")]
    NotFile(String),
    /// It is not a text.
    #[error("{0} is not a text file")]
    NotText(String),
    /// It would hold the window up.
    #[error("{path} is too big to open, {why}")]
    TooBig {
        /// The path of the file.
        path: String,
        /// How big it is and what the limit is.
        why: String,
    },
    /// The copy of the document is gone and did not come back.
    #[error("{0} cannot be saved now")]
    NotNow(String),
    /// Nobody has it open, by its path.
    #[error("The document {0} does not exist")]
    NotOpen(String),
    /// The disk does not give it.
    #[error("{what} cannot be read")]
    Unreadable {
        /// The file or the folder.
        what: String,
        /// What the disk says.
        source: Arc<io::Error>,
    },
    /// What holds the copies of the documents has failed.
    #[error("{what}")]
    Failed {
        /// What was not done, in a sentence without its full stop.
        what: String,
        /// Why.
        source: Arc<dyn std::error::Error + Send + Sync>,
    },
    /// git cannot compare it.
    #[error(transparent)]
    Git(git::Error),
    /// A language has no colours, in words for the user. The text is there all the same.
    #[error("{0}")]
    NoColours(String),
}

impl diagnostics::Failure for Error {
    fn is_refusal(&self) -> bool {
        match self {
            Self::Unreadable { .. } | Self::Failed { .. } => false,
            Self::Git(error) => error.is_refusal(),
            _ => true,
        }
    }
}

/// By what the user is told, an error of the disk cannot be compared.
impl PartialEq for Error {
    fn eq(&self, other: &Self) -> bool {
        let cause = |it: &Self| it.source().map(ToString::to_string);
        self.to_string() == other.to_string() && cause(self) == cause(other)
    }
}

impl Error {
    /// The disk has not given `what`, such as `The file a.rs`.
    pub(crate) fn of_disk(path: &str, error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => Self::NotFound(path.to_string()),
            _ => Self::Unreadable {
                what: format!("The file {path}"),
                source: error.into(),
            },
        }
    }

    /// What runs the language servers of the folder has not started.
    pub(crate) fn of_answer(what: String, error: root::Error) -> Self {
        match error {
            root::Error::Folder { cwd, source }
                if source.kind() == io::ErrorKind::NotFound =>
            {
                Self::NoFolder(cwd)
            }
            root::Error::Folder { cwd, source } => Self::Unreadable {
                what: format!("The folder {}", cwd.display()),
                source,
            },
            source => Self::Failed {
                what,
                source: Arc::new(source),
            },
        }
    }
}

/// Why a copy gave no answer.
#[derive(Clone, Debug, PartialEq)]
pub enum CopyError {
    /// Whether it still did what was asked is not known.
    Ended,
    /// The copy has another text than the one with that number, so it needs
    /// [`crate::DocumentCopy::replace`].
    OutOfStep,
    /// It has tried and could not.
    Failed(Error),
}
