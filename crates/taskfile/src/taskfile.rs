//! The tasks that can be run in a folder, by its Taskfile.
//!
//! [`Taskfile`] has those of the folder that the tools of the window work over. It asks [`Tasks`], which is
//! [`LocalTasks`] in the application. A task runs in a terminal.

#![deny(missing_docs)]

mod error;
mod local;
mod state;

use std::path::Path;

use loadable::Listing;

pub use error::Error;
pub use local::LocalTasks;
pub use state::{Event, Taskfile};

/// A task that can be run by its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    /// What it is run by.
    pub name: String,
    /// What it does, in the words of who wrote it.
    pub description: String,
}

/// Lists the tasks of folders.
pub trait Tasks: Send + Sync {
    /// The tasks with a description, those of the included files too. Without a Taskfile there are none.
    /// It waits for a program, so it belongs to a background thread.
    ///
    /// # Errors
    ///
    /// [`Error::Unreadable`]. That there is no program for them is only a problem of the listing.
    fn tasks(&self, cwd: &Path) -> Result<Listing<Task, Error>, Error>;
}
