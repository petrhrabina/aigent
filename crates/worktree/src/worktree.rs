//! The worktrees: folders with a branch of their own, where a project is worked on. They come and go, also
//! by a terminal or by Claude.
//!
//! [`Worktrees`] has those of the workspace in sight. It asks [`Store`], which is [`LocalStore`] in the
//! application: what worktrees there are knows git, in which project each one is knows the database.

#![deny(missing_docs)]

mod error;
mod local;
pub mod repository;
mod state;
mod table;
mod watch;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use futures::channel::mpsc::UnboundedReceiver;
use project::ProjectId;

pub use error::Error;
pub use local::{LocalStore, Tenant};
pub use state::{Event, Worktrees};
pub use table::Folder;

db::id! {
    /// Of a worktree. It is its folder, so one that was made elsewhere needs no record.
    WorktreeId
}

/// A place where a project is worked on.
#[derive(Clone, Debug, PartialEq)]
pub struct Worktree {
    /// Its id.
    pub id: WorktreeId,
    /// `None` for one that nobody has put in a project, as it was made in a terminal or by Claude.
    pub project: Option<ProjectId>,
    /// That of its branch, or of its folder when it is on none.
    pub name: String,
    /// The id of the commit when it is on no branch.
    pub branch: String,
    /// Its folder.
    pub cwd: PathBuf,
    /// The folder is no longer on the disk, only its threads are left.
    pub missing: bool,
    /// git was told to keep it, and why, which can be empty. It cannot be removed until it is unlocked.
    pub locked: Option<String>,
}

/// A worktree to be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct New {
    /// The project it is for.
    pub project: ProjectId,
    /// The branch it is over. One that does not exist is made.
    pub branch: String,
    /// Where a new branch begins, `None` is the last commit of the main folder.
    pub from: Option<String>,
    /// Where its folder is to be, from the main one or from `~`. `None` is the usual place.
    pub folder: Option<PathBuf>,
}

/// What goes away with a worktree. The user sees it before they agree to its removal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loss {
    /// `None` when it is on no branch.
    pub branch: Option<String>,
    /// The files that differ from the last commit, and those that git does not know.
    pub files: Vec<LostFile>,
    /// What git ignores, from the folder. The path of a folder ends in `/`.
    pub ignored: Vec<String>,
    /// The commits that nothing but its branch leads to, the last one first. They are lost only with the
    /// branch, and without a branch with the worktree.
    pub commits: Vec<String>,
}

/// A file whose text is not in git.
#[derive(Clone, Debug, PartialEq)]
pub struct LostFile {
    /// The path from the folder.
    pub path: String,
    /// `None` for one that was deleted.
    pub modified: Option<SystemTime>,
}

/// Knows the worktrees and makes and removes them. Its calls wait for git, so they belong to a background
/// thread. `main` is the main folder of a workspace.
pub trait Store: Send + Sync {
    /// [`Store::list`] of the repository that the folder is in has another answer: one was made, removed,
    /// locked or has another branch, here or by another program. It is told of the folder of
    /// [`Self::watch`], and of what was done here.
    fn changed(&self) -> UnboundedReceiver<PathBuf>;

    /// The worktrees of this main folder are in sight from now on, in place of those before. It does not
    /// wait.
    fn watch(&self, main: Option<&Path>);

    /// Those of all projects, and those in none. A folder in no repository has none.
    ///
    /// # Errors
    ///
    /// [`Error::Git`] when git cannot list them, [`Error::Database`] when it is not known in what projects
    /// they are.
    fn list(&self, main: &Path) -> Result<Vec<Worktree>, Error>;

    /// Makes a worktree with its folder. The hooks of the repository run and it takes as long as they
    /// do.
    ///
    /// # Errors
    ///
    /// [`Error::NoName`] without a branch, [`Error::Project`] when there is no such project,
    /// [`Error::Place`] and [`Error::Folder`] when the folder cannot be there. [`Error::Git`] with what git
    /// and the hooks have said, such as that the place is taken or that `from` is no commit.
    fn add(&self, new: &New) -> Result<Worktree, Error>;

    /// Puts the worktree and its threads in a project, `None` takes it out of its own.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is no such worktree, [`Error::Project`] when there is no such
    /// project, [`Error::Elsewhere`] when it is of another workspace.
    fn assign(
        &self,
        main: &Path,
        id: &WorktreeId,
        project: Option<&ProjectId>,
    ) -> Result<(), Error>;

    /// What would be lost with the worktree now.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is no such worktree. When it cannot be removed: [`Error::Used`] when
    /// something works in it, [`Error::Workspace`] when a workspace is in its folder, and [`Error::Git`]
    /// when it is locked or another worktree is in it.
    fn loss(&self, main: &Path, id: &WorktreeId) -> Result<Loss, Error>;

    /// Ends every Claude in the worktree and removes it with its folder, and the branch too when
    /// `with_branch`. `agreed` is what the user knows would be lost: when it is something else by now,
    /// nothing is removed. What was in the changed files is in the trash. The threads of a removed
    /// worktree stay with the project.
    ///
    /// # Errors
    ///
    /// Those of [`Store::loss`], and [`Error::Changed`] when something else than `agreed` would be lost.
    fn remove(
        &self,
        main: &Path,
        id: &WorktreeId,
        agreed: &Loss,
        with_branch: bool,
    ) -> Result<(), Error>;
}
