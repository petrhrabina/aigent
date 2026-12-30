//! Why work with the database did not succeed, before the error has words for the user.

use domain::BackendError;

pub(crate) type Attempt<T> = Result<T, Fault>;

pub(crate) enum Fault {
    /// It has them already: the rules do not allow it, or the thing does not exist.
    Told(BackendError),
    Database(db::Error),
}

impl Fault {
    /// `what` failed, unless the error says it better itself.
    pub(crate) fn told(self, what: impl Into<String>) -> BackendError {
        match self {
            Self::Told(error) => error,
            Self::Database(cause) => BackendError::failed(what, cause),
        }
    }
}

impl From<BackendError> for Fault {
    fn from(error: BackendError) -> Self {
        Self::Told(error)
    }
}

impl From<rusqlite::Error> for Fault {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.into())
    }
}

impl From<db::Error> for Fault {
    fn from(error: db::Error) -> Self {
        Self::Database(error)
    }
}
