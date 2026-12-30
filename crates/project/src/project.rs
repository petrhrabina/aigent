//! The projects: long-lived contexts of the work in a workspace. A project does not end, it is only put
//! away.
//!
//! [`Projects`] has those of the workspace in sight. It asks [`Store`], which is [`LocalStore`] in the
//! application. A project belongs to the main folder of its workspace, so a workspace that was removed
//! and added again finds its projects.

#![deny(missing_docs)]

mod error;
mod local;
mod state;
mod table;

use std::path::{Path, PathBuf};

use futures::channel::mpsc::UnboundedReceiver;

pub use error::Error;
pub use local::LocalStore;
pub use state::{Event, Projects};

db::id! {
    /// Of a project.
    ProjectId
}

/// A long-lived context of work.
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    /// Its id.
    pub id: ProjectId,
    /// The main folder of its workspace.
    pub main: PathBuf,
    /// The name, which no other project of the workspace has.
    pub name: String,
    /// What it is about, in the words of the user.
    pub description: String,
    /// It is put away.
    pub archived: bool,
}

/// Keeps the projects. Its calls wait for the disk, so they belong to a background thread.
pub trait Store: Send + Sync {
    /// The projects of some workspace are others.
    fn changed(&self) -> UnboundedReceiver<()>;

    /// Those of the workspace over the folder `main`, the archived ones too, the oldest first.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] when they cannot be read.
    fn list(&self, main: &Path) -> Result<Vec<Project>, Error>;

    /// Adds a project to the workspace over the folder `main`.
    ///
    /// # Errors
    ///
    /// [`Error::NoName`] for an empty name, [`Error::Taken`] for one that the workspace has already.
    fn add(
        &self,
        main: &Path,
        name: &str,
        description: &str,
    ) -> Result<Project, Error>;

    /// Gives it another name.
    ///
    /// # Errors
    ///
    /// Those of [`Store::add`], and [`Error::Unknown`] when there is no such project.
    fn rename(&self, id: &ProjectId, name: &str) -> Result<(), Error>;

    /// Gives it another description.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is no such project.
    fn describe(&self, id: &ProjectId, description: &str) -> Result<(), Error>;

    /// Puts it away, or takes it back.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is no such project.
    fn set_archived(&self, id: &ProjectId, is_archived: bool) -> Result<(), Error>;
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
