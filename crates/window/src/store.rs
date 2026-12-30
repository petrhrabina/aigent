//! What the window itself asks of the outside: its layout of the last run, and the end of what serves a
//! folder that it does not work over any more.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use db::Database;
use root::Roots;

use crate::{Error, Layout};

/// The key of the layout in the database.
const KEY: &str = "layout";

/// How long the end of the application waits for the language servers. One that does not listen is
/// killed a bit sooner.
const TO_END: Duration = Duration::from_secs(4);

/// Keeps the layout between two runs. The calls wait for the disk, so they belong to a background thread.
pub trait Store: Send + Sync {
    /// The layout of the last run, `None` when there was none.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] when it cannot be read, [`Error::Broken`] when it is no layout.
    fn layout(&self) -> Result<Option<Layout>, Error>;

    /// Keeps this one in place of the last one.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] when it cannot be written, what was there before stays.
    fn keep_layout(&self, layout: &Layout) -> Result<(), Error>;
}

/// The layout in the database of the application.
pub struct LocalStore(Database);

impl LocalStore {
    /// Over the database that the parts of the window have too.
    #[must_use]
    pub fn new(database: Database) -> Self {
        Self(database)
    }
}

impl Store for LocalStore {
    fn layout(&self) -> Result<Option<Layout>, Error> {
        let kept = self.0.state(KEY)?;
        let layout = kept.map(serde_json::from_value).transpose();
        layout.map_err(|error| Error::Broken(Arc::new(error)))
    }

    fn keep_layout(&self, layout: &Layout) -> Result<(), Error> {
        let layout = serde_json::to_value(layout);
        let layout = layout.map_err(|error| Error::Broken(Arc::new(error)))?;
        Ok(self.0.set_state(KEY, &layout)?)
    }
}

/// Knows which folders the window works over, and ends what serves the others.
pub trait Folders: Send + Sync {
    /// The window works over these. The others need not be watched, and what serves them can end after a
    /// while. It does not wait.
    fn watch(&self, folders: &[PathBuf]);

    /// The folder is no workspace any more, so what serves it ends. It can wait for it.
    fn forget(&self, folder: &Path);

    /// The application ends. Ends the programs that would go on without it, and waits for them for a
    /// moment.
    fn end(&self);
}

impl Folders for Roots {
    fn watch(&self, folders: &[PathBuf]) {
        self.show(folders);
    }

    fn forget(&self, folder: &Path) {
        self.close(folder);
    }

    fn end(&self) {
        Self::end(self, TO_END);
    }
}
