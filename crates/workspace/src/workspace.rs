//! The workspaces: the folders that the user works in, in the order they have chosen. One is the main folder of
//! a repository, or a worktree of it, which stands right after it. What is not of a folder but of the
//! repository, such as its pages, is of [`Workspace::owner`].
//!
//! [`Workspaces`] is the list that the window shows. It asks [`Store`], which is [`LocalStore`] in the
//! application. Which of them is in sight decides the window.

#![deny(missing_docs)]

mod error;
mod local;
mod order;
mod state;
mod table;

use std::path::{Path, PathBuf};

use futures::channel::mpsc::UnboundedReceiver;

pub use error::Error;
pub use local::LocalStore;
pub use order::{gathered, shifted};
pub use state::{Event, Workspaces};

db::id! {
    /// Of a workspace. One that was removed and added again has another one.
    WorkspaceId
}

/// A folder that is worked in.
#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    /// Its id.
    pub id: WorkspaceId,
    /// The name, which the user can change and which can be that of another one too.
    pub name: String,
    /// A short path, which is unique, unlike the name.
    pub label: String,
    /// Its folder.
    pub cwd: PathBuf,
    /// The main folder of its repository. It is `cwd` but in a worktree.
    pub main: PathBuf,
    /// For a worktree the workspace over `main`, which is always in the list too. `None` in a main folder and
    /// in a folder that is in no repository.
    pub repository: Option<WorkspaceId>,
    /// The folder is no longer on the disk, or its disk is not connected.
    pub missing: bool,
}

impl Workspace {
    /// The workspace whose are the pages, projects, records, workflows, runs and threads that are seen here.
    /// That is the one over the main folder, so a worktree never has any of its own.
    #[must_use]
    pub fn owner(&self) -> &WorkspaceId {
        self.repository.as_ref().unwrap_or(&self.id)
    }

    /// Whether it is a worktree of another workspace.
    #[must_use]
    pub fn is_worktree(&self) -> bool {
        self.repository.is_some()
    }
}

/// Keeps the list. Its calls wait for the disk, so they belong to a background thread.
pub trait Store: Send + Sync {
    /// The list has another answer: one came, went, moved or has another name.
    fn changed(&self) -> UnboundedReceiver<()>;

    /// All of them, in the order of the user.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] when the list cannot be read.
    fn list(&self) -> Result<Vec<Workspace>, Error>;

    /// Adds a folder to the end of the list, with the name of the folder.
    ///
    /// # Errors
    ///
    /// [`Error::Missing`] when the folder is not on the disk, and an error of its own for each folder that
    /// cannot be a workspace or is one already.
    fn add(&self, folder: &Path) -> Result<Workspace, Error>;

    /// Adds a worktree of the repository whose main folder is `main`, right after that and its other
    /// worktrees. The repository is added too when it is not in the list.
    ///
    /// # Errors
    ///
    /// Those of [`Store::add`], of whichever of the two folders.
    fn add_worktree(&self, folder: &Path, main: &Path) -> Result<Workspace, Error>;

    /// Gives it another name.
    ///
    /// # Errors
    ///
    /// [`Error::NoName`] for an empty one, [`Error::Unknown`] when there is no such workspace.
    fn rename(&self, id: &WorkspaceId, name: &str) -> Result<(), Error>;

    /// Forgets it and its worktrees, and says what they were, itself first. The folders stay on the disk as
    /// they are.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is no such workspace.
    fn remove(&self, id: &WorkspaceId) -> Result<Vec<Workspace>, Error>;

    /// Moves it by one place, as [`shifted`] does. At the end of its way it stays.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is no such workspace.
    fn shift(&self, id: &WorkspaceId, is_up: bool) -> Result<(), Error>;
}

/// The name of the workspace over `folder`, until the user gives it another.
#[must_use]
pub fn folder_name(folder: &Path) -> String {
    // The root of the disk has no name.
    let name = folder.file_name().unwrap_or(folder.as_os_str());
    name.to_string_lossy().into_owned()
}

/// A name from the user without the spaces around it.
///
/// # Errors
///
/// [`Error::NoName`] when nothing is left of it.
pub fn checked_name(name: &str) -> Result<&str, Error> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::NoName);
    }
    Ok(name)
}
