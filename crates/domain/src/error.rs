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
        let mut causes = Vec::new();
        let mut source = self.source();
        while let Some(cause) = source {
            causes.push(cause.to_string());
            source = cause.source();
        }
        causes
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

impl Eq for BackendError {}

impl PartialEq for BackendError {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.message == other.message
            && self.causes() == other.causes()
    }
}
