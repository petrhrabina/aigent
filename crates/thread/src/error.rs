//! Why a thread cannot do what the user wants.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use crate::ThreadId;

/// Why something with a thread was not done.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// Nobody knows the thread, it may be gone since.
    #[error("The thread {0} does not exist")]
    Unknown(ThreadId),
    /// Somebody has deleted the conversation, such as Claude Code after a month.
    #[error("The conversation is no longer on the disk. Start a new thread")]
    Gone,
    /// The title is empty.
    #[error("A thread needs a name")]
    NoName,
    /// The message is empty.
    #[error("The message is empty")]
    Empty,
    /// It would leave the thread with another conversation than the one it is known by.
    #[error("A thread is one conversation, start a new thread instead")]
    BeginsAnew,
    /// The user has stopped the message on its way.
    #[error("It was stopped before it was sent")]
    Stopped,
    /// The message was handed over and it is late to take it back.
    #[error("Claude has already read the message")]
    AlreadyRead,
    /// It was sent or taken out meanwhile.
    #[error("The message is not in the queue any more")]
    NotQueued,
    /// There is no answer to stop.
    #[error("The thread has already finished")]
    Finished,
    /// The end of its Claude would end what it does.
    #[error("Claude works in the thread, stop it first")]
    Working,
    /// The request was answered or withdrawn meanwhile.
    #[error("Claude does not ask for it any more")]
    NotAsked,
    /// The decision is not one for this kind of a request.
    #[error("This is no answer to what Claude asks")]
    WrongAnswer,
    /// The mode of this name is only in the settings of Claude Code.
    #[error("The mode {0} cannot be chosen here")]
    Mode(&'static str),
    /// Claude has said no to an option.
    #[error("Claude did not take the {what}: {reason}")]
    NotTaken {
        /// Which one.
        what: &'static str,
        /// Its words.
        reason: String,
    },
    /// The project is of another workspace.
    #[error("The project is in another workspace than the thread")]
    Elsewhere,
    /// Claude needs its folder.
    #[error("The folder {} is not on the disk, Claude has nowhere to work", .0.display())]
    NoFolder(PathBuf),
    /// There is no thread of the worktree and none can be made.
    #[error("The folder of the worktree is missing and it has no thread")]
    NoWorktreeFolder,
    /// A thread is made in the workspace in sight.
    #[error("Choose a workspace and a profile first")]
    NothingSelected,
    /// The program was not found.
    #[error(
        "Claude Code is not installed. Install it from https://claude.com/claude-code and try again"
    )]
    NotInstalled,
    /// Claude has failed or has not answered.
    #[error("{what}")]
    Claude {
        /// What was not done, with what to do when that is known.
        what: String,
        /// The words of Claude.
        source: Arc<dyn std::error::Error + Send + Sync>,
    },
    /// Git does not say what worktrees there are.
    #[error("The worktrees are not known")]
    NoWorktrees(#[source] Arc<io::Error>),
    /// The system gives no more threads.
    #[error("{what}")]
    NoThread {
        /// What cannot go on without it.
        what: &'static str,
        /// Why.
        source: Arc<io::Error>,
    },
    /// The window has ended meanwhile.
    #[error("The change was interrupted")]
    Interrupted,
    /// Of the project the thread is moved to.
    #[error(transparent)]
    Project(#[from] project::Error),
    /// Of the worktree the thread is in.
    #[error(transparent)]
    Worktree(#[from] worktree::Error),
    /// Of the workspace.
    #[error(transparent)]
    Workspace(#[from] workspace::Error),
    /// What the application keeps cannot be read or written.
    #[error(transparent)]
    Database(#[from] db::Error),
}

impl Error {
    /// Claude has failed, `what` was not done by it.
    pub fn claude(
        what: impl Into<String>,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self::Claude {
            what: what.into(),
            source: Arc::new(source),
        }
    }
}

impl diagnostics::Failure for Error {
    fn is_refusal(&self) -> bool {
        match self {
            Self::Unknown(_)
            | Self::Gone
            | Self::Claude { .. }
            | Self::NoWorktrees(_)
            | Self::NoThread { .. }
            | Self::Interrupted
            | Self::Database(_) => false,
            Self::Project(error) => error.is_refusal(),
            Self::Worktree(error) => error.is_refusal(),
            Self::Workspace(error) => error.is_refusal(),
            _ => true,
        }
    }
}

/// The same words with the same causes. By it a view knows that nothing has changed.
impl PartialEq for Error {
    fn eq(&self, other: &Self) -> bool {
        self.to_string() == other.to_string()
            && loadable::causes(self) == loadable::causes(other)
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.into())
    }
}
