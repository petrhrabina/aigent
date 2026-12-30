use crate::ProjectId;

/// Why the projects are not as it was asked for.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// There is none with this id.
    #[error("The project {0} does not exist")]
    Unknown(ProjectId),
    /// Nothing was left of the name.
    #[error("A project needs a name")]
    NoName,
    /// Another one of the workspace has it. The size of its letters does not matter.
    #[error("The project “{0}” already exists")]
    Taken(String),
    /// The projects cannot be read or written.
    #[error(transparent)]
    Database(#[from] db::Error),
}

impl diagnostics::Failure for Error {
    fn is_refusal(&self) -> bool {
        !matches!(self, Self::Database(_))
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.into())
    }
}
