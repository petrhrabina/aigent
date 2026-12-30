//! The list in the database of the application.

use std::path::Path;
use std::sync::Arc;
use std::{env, io};

use db::{Changed, Database};
use events::Sender;
use futures::channel::mpsc::UnboundedReceiver;

use crate::table::{self, Row};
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
        let mut rows = self.database.read(table::list)?.into_iter();
        let row = rows.find(|row| row.id == *id);
        row.map(workspace).ok_or_else(|| Error::Unknown(id.clone()))
    }

    /// Adds a workspace over `cwd`, which need not be on the disk. Two paths to one folder, such as by a
    /// link, are two folders here.
    ///
    /// # Errors
    ///
    /// [`Error::Known`] when the folder is a workspace already, [`Error::Path`] when its path cannot be
    /// kept.
    pub fn add_as(&self, name: &str, cwd: &Path) -> Result<Workspace, Error> {
        let (name, cwd) = (name.to_string(), cwd.to_path_buf());
        let (row, views) = self.database.write(move |it| {
            let row = table::add(it, name, &cwd)?;
            Ok::<_, Error>((row, db::views(it)?))
        })?;
        // What an earlier workspace over the folder had is here again.
        self.tell(&Changed::everywhere(views));
        Ok(workspace(row))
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
        let rows = self.database.read(table::list)?;
        Ok(rows.into_iter().map(workspace).collect())
    }

    fn add(&self, folder: &Path) -> Result<Workspace, Error> {
        // A link and the folder it leads to are one workspace.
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
        self.add_as(&folder_name(&cwd), &cwd)
    }

    fn rename(&self, id: &WorkspaceId, name: &str) -> Result<(), Error> {
        let (id, name) = (id.clone(), checked_name(name)?.to_string());
        self.database
            .write(move |it| table::rename(it, &id, &name))?;
        self.tell(&Changed::everywhere([VIEW.to_string()]));
        Ok(())
    }

    fn remove(&self, id: &WorkspaceId) -> Result<Workspace, Error> {
        let id = id.clone();
        let (row, views) = self.database.write(move |it| {
            let row = table::remove(it, &id)?;
            Ok::<_, Error>((row, db::views(it)?))
        })?;
        // All that was of it is of nobody now.
        self.tell(&Changed::everywhere(views));
        Ok(workspace(row))
    }

    fn move_to(&self, id: &WorkspaceId, to: usize) -> Result<(), Error> {
        let id = id.clone();
        self.database.write(move |it| table::move_to(it, &id, to))?;
        self.tell(&Changed::everywhere([VIEW.to_string()]));
        Ok(())
    }
}

/// The workspace by its record, with what only the disk knows.
fn workspace(row: Row) -> Workspace {
    Workspace {
        id: row.id,
        name: row.name,
        label: short_path(&row.cwd, env::home_dir().as_deref()),
        missing: !row.cwd.is_dir(),
        cwd: row.cwd,
    }
}

/// The path with `~` in place of the folder of the user.
fn short_path(path: &Path, home: Option<&Path>) -> String {
    let inside = home.and_then(|home| path.strip_prefix(home).ok());
    match inside {
        Some(inside) if inside.as_os_str().is_empty() => "~".to_string(),
        Some(inside) => format!("~/{}", inside.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_inside_the_folder_of_the_user_is_short() {
        let home = Path::new("/Users/me");
        for (path, short) in [
            ("/Users/me/code/app", "~/code/app"),
            ("/Users/me", "~"),
            ("/Users/meadow/app", "/Users/meadow/app"),
            ("/opt/app", "/opt/app"),
        ] {
            assert_eq!(short_path(Path::new(path), Some(home)), short);
        }
        assert_eq!(short_path(home, None), "/Users/me");
    }
}
