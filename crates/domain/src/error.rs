//! An error of the backend with its causes.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

pub type Result<T> = std::result::Result<T, BackendError>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ErrorKind {
    /// The thing does not exist, it may be gone since.
    NotFound,
    /// The rules do not allow it, such as a second run at once. It is no fault.
    Refused,
    /// This backend does not have it, see [`crate::Backend::offers`].
    NotOffered,
    /// A read or a write failed.
    Failed,
}

/// The cause is in an `Arc`, so that the error can be copied to the state of the application.
#[derive(Clone, Debug)]
pub struct BackendError {
    pub kind: ErrorKind,
    /// What failed, in words for the user.
    pub message: String,
    cause: Option<Arc<dyn Error + Send + Sync>>,
}

impl BackendError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            cause: None,
        }
    }

    pub fn not_found(what: impl fmt::Display) -> Self {
        Self::new(ErrorKind::NotFound, format!("{what} does not exist"))
    }

    pub fn refused(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Refused, message)
    }

    /// `what` is the name of the call.
    pub fn not_offered(what: impl fmt::Display) -> Self {
        Self::new(ErrorKind::NotOffered, format!("Not available yet: {what}"))
    }

    pub fn failed(
        message: impl Into<String>,
        cause: impl Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            cause: Some(Arc::new(cause)),
            ..Self::new(ErrorKind::Failed, message)
        }
    }

    /// The causes from the nearest to the original.
    #[must_use]
    pub fn causes(&self) -> Vec<String> {
        loadable::causes(self)
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for BackendError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        let cause = self.cause.as_deref()?;
        Some(cause)
    }
}

impl diagnostics::Failure for BackendError {
    fn is_refusal(&self) -> bool {
        self.kind == ErrorKind::Refused
    }
}

impl Eq for BackendError {}

impl PartialEq for BackendError {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.message == other.message
            && self.causes() == other.causes()
    }
}

/// While `Backend` and the part `git` stand next to each other.
impl From<git::Error> for BackendError {
    fn from(error: git::Error) -> Self {
        let mut same = Self {
            cause: None,
            ..Self::new(ErrorKind::Failed, error.to_string())
        };
        match error {
            git::Error::NoFolder(_) => same.kind = ErrorKind::NotFound,
            git::Error::Refused { said, .. } => {
                same.kind = ErrorKind::Refused;
                same.cause = said.map(|said| Arc::new(said) as Arc<_>);
            }
            git::Error::Failed { source, .. } => same.cause = Some(source),
        }
        same
    }
}

impl From<BackendError> for git::Error {
    fn from(error: BackendError) -> Self {
        match error.kind {
            ErrorKind::Refused if error.cause.is_none() => {
                Self::refused(error.message)
            }
            _ => Self::failed(error.message.clone(), error),
        }
    }
}

/// Until each part of the application asks for its workspace itself.
impl From<workspace::Error> for BackendError {
    fn from(error: workspace::Error) -> Self {
        match error {
            workspace::Error::Unknown(id) => {
                Self::not_found(format!("The workspace {id}"))
            }
            error if diagnostics::Failure::is_refusal(&error) => {
                Self::refused(error.to_string())
            }
            error => Self::failed("The workspaces cannot be read", error),
        }
    }
}

/// As [`From<workspace::Error>`].
impl From<project::Error> for BackendError {
    fn from(error: project::Error) -> Self {
        match error {
            project::Error::Unknown(id) => {
                Self::not_found(format!("The project {id}"))
            }
            error if diagnostics::Failure::is_refusal(&error) => {
                Self::refused(error.to_string())
            }
            error => Self::failed("The projects cannot be read", error),
        }
    }
}

/// As [`From<workspace::Error>`].
impl From<worktree::Error> for BackendError {
    fn from(error: worktree::Error) -> Self {
        match error {
            worktree::Error::Unknown(id) => {
                Self::not_found(format!("The worktree {id}"))
            }
            worktree::Error::Git(error) => error.into(),
            error if diagnostics::Failure::is_refusal(&error) => {
                Self::refused(error.to_string())
            }
            error => Self::failed("The worktrees cannot be read", error),
        }
    }
}

/// As [`From<workspace::Error>`].
impl From<record::Error> for BackendError {
    fn from(error: record::Error) -> Self {
        let message = error.to_string();
        match error {
            record::Error::NoSchema(_) | record::Error::NoWorkspace(_) => {
                Self::new(ErrorKind::NotFound, message)
            }
            record::Error::NoView { source, .. } => Self::failed(message, source),
            record::Error::NotRead { source, .. }
            | record::Error::NoFolder { source, .. } => {
                Self::failed(message, source)
            }
            record::Error::Database(error) => {
                Self::failed("The records cannot be read or written", error)
            }
            _ => Self::refused(message),
        }
    }
}

/// As [`From<workspace::Error>`].
impl From<transcript::Error> for BackendError {
    fn from(error: transcript::Error) -> Self {
        let message = error.to_string();
        match error {
            transcript::Error::NoTexts => Self::refused(message),
            transcript::Error::NotCompared(error) => Self::failed(message, error),
        }
    }
}
