//! The database with what is told about its failures, and the schemas of its records.

use std::path::Path;
use std::sync::Arc;

use db::{Changed, Database};
use domain::Result;
use rusqlite::{Connection, Transaction};

use crate::fault::{Attempt, Fault};
use crate::schema::Schemas;

/// The open database. Copies share it and it closes with the last of them.
#[derive(Clone)]
pub struct Store {
    database: Database,
    schemas: Arc<Schemas>,
}

impl Store {
    /// Opens the database in the file `path`, makes it when there is none, and moves an older one to
    /// the tables of today. The folder has to be there.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be opened or written, or when a newer version of the application
    /// has made it.
    pub fn open(path: &Path) -> std::result::Result<Self, db::Error> {
        Ok(Self::over(Database::open(path)?))
    }

    /// Over a database that is open already.
    #[must_use]
    pub fn over(database: Database) -> Self {
        Self {
            database,
            schemas: Arc::default(),
        }
    }

    /// The database itself.
    #[must_use]
    pub fn database(&self) -> &Database {
        &self.database
    }

    /// As [`Database::write`], `what_failed` is said of a failure.
    pub(crate) fn write<T: Send + 'static>(
        &self,
        what_failed: &str,
        work: impl FnOnce(&Transaction) -> Attempt<T> + Send + 'static,
    ) -> Result<T> {
        self.database
            .write(work)
            .map_err(|fault| fault.told(what_failed))
    }

    /// As [`Database::read`], `what_failed` is said of a failure.
    pub(crate) fn read<T>(
        &self,
        what_failed: &str,
        work: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T> {
        self.database
            .read(work)
            .map_err(|error| Fault::from(error).told(what_failed))
    }

    pub(crate) fn connect_to_read(&self) -> rusqlite::Result<Connection> {
        self.database.connect_to_read()
    }

    pub(crate) fn schemas(&self) -> &Schemas {
        &self.schemas
    }

    pub(crate) fn tell(&self, changed: &Changed) {
        self.database.tell(changed);
    }
}
