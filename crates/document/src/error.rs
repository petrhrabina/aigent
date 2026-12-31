use std::error::Error as _;
use std::io;
use std::sync::Arc;

/// Why something cannot be done with a file.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// There is no such file, by its path.
    #[error("The file {0} does not exist")]
    NotFound(String),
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

#[cfg(test)]
mod tests {
    use diagnostics::Failure as _;

    use super::*;

    #[test]
    fn only_what_has_gone_wrong_is_no_refusal() {
        let name = || "a.txt".to_string();
        let source = || Arc::new(io::Error::other("the disk hangs"));
        for (error, is_refusal) in [
            (Error::NotFound(name()), true),
            (Error::NotFile(name()), true),
            (Error::NotText(name()), true),
            (
                Error::TooBig {
                    path: name(),
                    why: "it has 101 MB".to_string(),
                },
                true,
            ),
            (Error::NotNow(name()), true),
            (Error::NotOpen(name()), true),
            (Error::NoColours("CSV has no colours".to_string()), true),
            (Error::Git(git::Error::refused("no")), true),
            (Error::Git(git::Error::NoFolder("app".into())), false),
            (
                Error::Unreadable {
                    what: name(),
                    source: source(),
                },
                false,
            ),
            (
                Error::Failed {
                    what: name(),
                    source: source(),
                },
                false,
            ),
        ] {
            assert_eq!(error.is_refusal(), is_refusal, "{error:?}");
        }
    }
}
