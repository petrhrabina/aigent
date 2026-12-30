use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use crate::WorktreeId;

/// Why the worktrees are not as it was asked for.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// There is none with this id.
    #[error("The worktree {0} does not exist")]
    Unknown(WorktreeId),
    /// The branch has no name.
    #[error("A worktree needs a name")]
    NoName,
    /// The path is not one of a folder.
    #[error("{} cannot be a folder", .0.display())]
    Place(PathBuf),
    /// The folders above it cannot be made.
    #[error("The folder {} cannot be made", .folder.display())]
    Folder {
        /// Which one.
        folder: PathBuf,
        /// Why.
        source: Arc<io::Error>,
    },
    /// A worktree and its project are of one workspace.
    #[error("The project is in another workspace than the worktree")]
    Elsewhere,
    /// Something works in it. It says what, and what to do about it.
    #[error("{0}")]
    Used(String),
    /// A workspace has its folder there.
    #[error("The workspace {0} is in its folder, remove that from the list first")]
    Workspace(String),
    /// The user has agreed to something else.
    #[error("The worktree has changed meanwhile, so nothing was removed")]
    Changed,
    /// The window was closed before the end.
    #[error("The change was interrupted")]
    Interrupted,
    /// git, a hook or a rule of the repository does not allow it, or it has gone wrong.
    #[error(transparent)]
    Git(#[from] git::Error),
    /// The project is not known.
    #[error(transparent)]
    Project(#[from] project::Error),
    /// The workspaces are not known.
    #[error(transparent)]
    Workspaces(#[from] workspace::Error),
    /// What is known of the worktrees cannot be read or written.
    #[error(transparent)]
    Database(#[from] db::Error),
}

impl diagnostics::Failure for Error {
    fn is_refusal(&self) -> bool {
        match self {
            Self::Folder { .. } | Self::Interrupted | Self::Database(_) => false,
            Self::Git(error) => error.is_refusal(),
            Self::Project(error) => error.is_refusal(),
            Self::Workspaces(error) => error.is_refusal(),
            _ => true,
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.into())
    }
}
