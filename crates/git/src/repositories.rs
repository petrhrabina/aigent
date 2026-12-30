//! What the changes need of git itself.

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::channel::mpsc::UnboundedReceiver;

use crate::{Error, Patch, Status};

/// The hooks of a repository run its tests too, so a commit of minutes is not slow.
pub const HOOKS: Duration = Duration::from_mins(30);

/// What a repository says by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Changed {
    /// [`Repositories::status`] of the folder has another answer.
    Status(PathBuf),
    /// [`Repositories::diff`] can have another answer for the files of the folder: something was
    /// written there, or committed. It comes also when the list of the changes is the same.
    Patches(PathBuf),
}

/// The repositories in which folders are. The calls wait for git, and those that change it for its hooks
/// too, so they belong to a background thread. Paths of files are from the folder `cwd`.
pub trait Repositories: Send + Sync {
    /// What changes from now on.
    fn changed(&self) -> UnboundedReceiver<Changed>;

    /// The branch and the changed files. A folder that is in no repository has no branch.
    ///
    /// # Errors
    ///
    /// [`Error::NoFolder`] when the folder is gone, [`Error::Failed`] when git cannot read it.
    fn status(&self, cwd: &Path) -> Result<Status, Error>;

    /// What the file has against the last commit, or all changed ones when `path` is `None`. The context
    /// is the whole file.
    ///
    /// # Errors
    ///
    /// Those of [`Self::status`].
    fn diff(&self, cwd: &Path, path: Option<&str>) -> Result<Patch, Error>;

    /// Puts the files into the next commit as they are on the disk now, or takes them out of it.
    ///
    /// # Errors
    ///
    /// Fails when git refuses it.
    fn set_staged(
        &self,
        cwd: &Path,
        paths: &[String],
        is_staged: bool,
    ) -> Result<(), Error>;

    /// Commits what is staged, all of it: what was staged in a terminal too. The hooks of the
    /// repository run, which can take minutes.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] with what git or a hook says.
    fn commit(&self, cwd: &Path, message: &str) -> Result<(), Error>;

    /// Brings the files back to the last commit. What they were is in the Trash.
    ///
    /// # Errors
    ///
    /// Fails when git refuses it or a file cannot be moved.
    fn throw_away(&self, cwd: &Path, paths: &[String]) -> Result<(), Error>;
}
