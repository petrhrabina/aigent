//! The workspaces: the codebases that the user works in, in the order they have chosen.
//!
//! [`Workspaces`] is the list that the window shows. It asks [`Store`], which is [`LocalStore`] in the
//! application. Which of them is in sight decides the window.

#![deny(missing_docs)]

mod error;
mod local;
mod state;
mod table;

use std::path::{Path, PathBuf};

use futures::channel::mpsc::UnboundedReceiver;

pub use error::Error;
pub use local::LocalStore;
pub use state::{Event, Workspaces};

db::id! {
    /// Of a workspace. One that was removed and added again has another one.
    WorkspaceId
}

/// A codebase with its main folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    /// Its id.
    pub id: WorkspaceId,
    /// The name, which the user can change and which can be that of another one too.
    pub name: String,
    /// A short path, which is unique, unlike the name.
    pub label: String,
    /// The main folder.
    pub cwd: PathBuf,
    /// The folder is no longer on the disk, or its disk is not connected.
    pub missing: bool,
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

    /// Gives it another name.
    ///
    /// # Errors
    ///
    /// [`Error::NoName`] for an empty one, [`Error::Unknown`] when there is no such workspace.
    fn rename(&self, id: &WorkspaceId, name: &str) -> Result<(), Error>;

    /// Forgets it, and says what it was. Its folder stays on the disk as it is.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is no such workspace.
    fn remove(&self, id: &WorkspaceId) -> Result<Workspace, Error>;

    /// Moves it so that it is at the index `to` of the list. The others keep their order.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is no such workspace, [`Error::Outside`] when the list has no such
    /// index.
    fn move_to(&self, id: &WorkspaceId, to: usize) -> Result<(), Error>;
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
