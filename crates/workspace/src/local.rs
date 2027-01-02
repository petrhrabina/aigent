//! The list in the database of the application.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use db::{Changed, Database};
use events::Sender;
use futures::channel::mpsc::UnboundedReceiver;

use crate::table;
use crate::{Error, Store, Workspace, WorkspaceId, checked_name, folder_name};

/// The view of the list that pages read.
const VIEW: &str = "workspaces";

/// That of the person who runs the application. Copies are the same one.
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

    /// The one with this id.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is none, [`Error::Database`] when the list cannot be read.
    pub fn find(&self, id: &WorkspaceId) -> Result<Workspace, Error> {
        let mut all = self.list()?.into_iter();
        let found = all.find(|it| it.id == *id);
        found.ok_or_else(|| Error::Unknown(id.clone()))
    }

    /// Adds a workspace over `cwd`, which need not be on the disk. Two paths to one folder, such as by a
    /// link, are two folders here.
    ///
    /// # Errors
    ///
    /// [`Error::Known`] when the folder is a workspace already, [`Error::Path`] when its path cannot be
    /// kept.
    pub fn add_as(&self, name: &str, cwd: &Path) -> Result<Workspace, Error> {
        self.insert(name, cwd, None)
    }

    fn insert(
        &self,
        name: &str,
        cwd: &Path,
        main: Option<&Path>,
    ) -> Result<Workspace, Error> {
        let (name, cwd) = (name.to_string(), cwd.to_path_buf());
        let main = main.map(Path::to_path_buf);
        let (added, views) = self.database.write(move |it| {
            let added = table::add(it, &name, &cwd, main.as_deref())?;
            Ok::<_, Error>((added, db::views(it)?))
        })?;
        // What an earlier workspace over the folder had is here again.
        self.tell(&Changed::everywhere(views));
        Ok(added)
    }

    fn tell(&self, views: &Changed) {
        self.database.tell(views);
        self.changed.send(&());
    }
}

impl Store for LocalStore {
    fn changed(&self) -> UnboundedReceiver<()> {
        self.changed.subscribe()
    }

    fn list(&self) -> Result<Vec<Workspace>, Error> {
        Ok(self.database.read(table::list)?)
    }

    fn add(&self, folder: &Path) -> Result<Workspace, Error> {
        let cwd = folder_of(folder)?;
        self.add_as(&folder_name(&cwd), &cwd)
    }

    fn add_worktree(&self, folder: &Path, main: &Path) -> Result<Workspace, Error> {
        let (cwd, main) = (folder_of(folder)?, folder_of(main)?);
        self.insert(&folder_name(&cwd), &cwd, Some(&main))
    }

    fn rename(&self, id: &WorkspaceId, name: &str) -> Result<(), Error> {
        let (id, name) = (id.clone(), checked_name(name)?.to_string());
        self.database
            .write(move |it| table::rename(it, &id, &name))?;
        self.tell(&Changed::everywhere([VIEW.to_string()]));
        Ok(())
    }

    fn remove(&self, id: &WorkspaceId) -> Result<Vec<Workspace>, Error> {
        let id = id.clone();
        let (removed, views) = self.database.write(move |it| {
            let removed = table::remove(it, &id)?;
            Ok::<_, Error>((removed, db::views(it)?))
        })?;
        // All that was of it is of nobody now.
        self.tell(&Changed::everywhere(views));
        Ok(removed)
    }

    fn shift(&self, id: &WorkspaceId, is_up: bool) -> Result<(), Error> {
        let id = id.clone();
        self.database
            .write(move |it| table::shift(it, &id, is_up))?;
        self.tell(&Changed::everywhere([VIEW.to_string()]));
        Ok(())
    }
}

/// The folder by the path that is kept. A link and the folder it leads to are one workspace.
fn folder_of(folder: &Path) -> Result<PathBuf, Error> {
    let cwd = fs::canonicalize(folder).map_err(|source| {
        let folder = folder.to_path_buf();
        match source.kind() {
            io::ErrorKind::NotFound => Error::Missing(folder),
            _ => Error::Folder {
                folder,
                source: Arc::new(source),
            },
        }
    })?;
    if !cwd.is_dir() {
        return Err(Error::NotFolder(folder.to_path_buf()));
    }
    Ok(cwd)
}
