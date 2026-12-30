//! A store in a folder of the test.

use std::path::{Path, PathBuf};

use record::{Owner, Records};
use store::Store;
use tempfile::TempDir;
use workspace::LocalStore;

pub struct World {
    folder: TempDir,
    pub store: Store,
}

impl World {
    pub fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(&folder.path().join("aigent.db")).unwrap();
        Self { folder, store }
    }

    pub fn database(&self) -> PathBuf {
        self.folder.path().join("aigent.db")
    }

    pub fn records(&self) -> Records {
        Records::new(self.store.database().clone())
    }

    pub fn workspaces(&self) -> LocalStore {
        LocalStore::new(self.store.database().clone())
    }

    pub fn workspace(&self, name: &str) -> Owner {
        let cwd = Path::new("/code").join(name);
        let row = self.workspaces().add_as(name, &cwd).unwrap();
        Owner {
            workspace: row.id,
            project: None,
        }
    }
}
