//! The projects in the database of the application.

use std::path::Path;

use db::{Changed, Database};
use events::Sender;
use futures::channel::mpsc::UnboundedReceiver;
use rusqlite::Transaction;

use crate::{Error, Project, ProjectId, Store, checked_name, table};

/// The view of the projects that pages read.
const VIEW: &str = "projects";

/// Those of the person who runs the application. Copies are the same ones.
#[derive(Clone)]
pub struct LocalStore {
    database: Database,
    changed: Sender<()>,
}

impl LocalStore {
    /// Over the tables of the database.
    #[must_use]
    pub fn new(database: Database) -> Self {
        Self {
            database,
            changed: Sender::default(),
        }
    }

    /// The one with this id, also an archived one.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is none, [`Error::Database`] when it cannot be read.
    pub fn find(&self, id: &ProjectId) -> Result<Project, Error> {
        let found = self.database.read(|it| table::find(it, id))?;
        found.ok_or_else(|| Error::Unknown(id.clone()))
    }

    fn change<T: Send + 'static>(
        &self,
        change: impl FnOnce(&Transaction) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let done = self.database.write(change)?;
        self.database.tell(&Changed::everywhere([VIEW.to_string()]));
        self.changed.send(&());
        Ok(done)
    }
}

impl Store for LocalStore {
    fn changed(&self) -> UnboundedReceiver<()> {
        self.changed.subscribe()
    }

    fn list(&self, main: &Path) -> Result<Vec<Project>, Error> {
        Ok(self.database.read(|it| table::list(it, main))?)
    }

    fn add(
        &self,
        main: &Path,
        name: &str,
        description: &str,
    ) -> Result<Project, Error> {
        let (main, name) = (main.to_path_buf(), checked_name(name)?.to_string());
        let description = description.trim().to_string();
        self.change(move |it| table::add(it, &main, &name, &description))
    }

    fn rename(&self, id: &ProjectId, name: &str) -> Result<(), Error> {
        let (id, name) = (id.clone(), checked_name(name)?.to_string());
        self.change(move |it| table::rename(it, &id, &name))
    }

    fn describe(&self, id: &ProjectId, description: &str) -> Result<(), Error> {
        let (id, description) = (id.clone(), description.trim().to_string());
        self.change(move |it| table::describe(it, &id, &description))
    }

    fn set_archived(&self, id: &ProjectId, is_archived: bool) -> Result<(), Error> {
        let id = id.clone();
        self.change(move |it| table::set_archived(it, &id, is_archived))
    }
}
