//! The list of the made-up workspaces.

use std::path::Path;

use futures::channel::mpsc::UnboundedReceiver;
use workspace::{Error, Store, Workspace, WorkspaceId, checked_name, folder_name};

use crate::{Data, FakeWorld, files};

/// Where it is in the list.
fn index_of(data: &Data, id: &WorkspaceId) -> Result<usize, Error> {
    let found = data.workspaces.iter().position(|(it, _)| it.id == *id);
    found.ok_or_else(|| Error::Unknown(id.clone()))
}

impl FakeWorld {
    /// The folder of the workspace is gone from the disk, or is there again.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is no such workspace.
    pub fn lose_folder(
        &self,
        id: &WorkspaceId,
        is_missing: bool,
    ) -> Result<(), Error> {
        let mut data = self.data();
        let index = index_of(&data, id)?;
        data.workspaces[index].0.missing = is_missing;
        drop(data);
        self.workspaces_changed.send(&());
        Ok(())
    }
}

impl Store for FakeWorld {
    fn changed(&self) -> UnboundedReceiver<()> {
        self.workspaces_changed.subscribe()
    }

    fn list(&self) -> Result<Vec<Workspace>, Error> {
        let data = self.answer();
        Ok(data.workspaces.iter().map(|(it, _)| it.clone()).collect())
    }

    fn add(&self, folder: &Path) -> Result<Workspace, Error> {
        let mut data = self.answer();
        if data.workspaces.iter().any(|(it, _)| it.cwd == folder) {
            return Err(Error::Known(folder.to_path_buf()));
        }
        let workspace = Workspace {
            id: WorkspaceId::new(data.new_id("workspace")),
            name: folder_name(folder),
            label: folder.display().to_string(),
            cwd: folder.to_path_buf(),
            missing: false,
        };
        data.files.push((folder.to_path_buf(), &files::UNKNOWN));
        drop(data);
        self.add_workspace_of_world(workspace.clone(), &[]);
        self.workspaces_changed.send(&());
        Ok(workspace)
    }

    fn rename(&self, id: &WorkspaceId, name: &str) -> Result<(), Error> {
        let name = checked_name(name)?;
        let mut data = self.answer();
        let index = index_of(&data, id)?;
        data.workspaces[index].0.name = name.to_string();
        drop(data);
        self.workspaces_changed.send(&());
        Ok(())
    }

    fn remove(&self, id: &WorkspaceId) -> Result<Workspace, Error> {
        let mut data = self.answer();
        let index = index_of(&data, id)?;
        let (removed, _) = data.workspaces.remove(index);
        drop(data);
        self.workspaces_changed.send(&());
        Ok(removed)
    }

    fn move_to(&self, id: &WorkspaceId, to: usize) -> Result<(), Error> {
        let mut data = self.answer();
        let from = index_of(&data, id)?;
        let count = data.workspaces.len();
        if to >= count {
            return Err(Error::Outside { to, count });
        }
        let moved = data.workspaces.remove(from);
        data.workspaces.insert(to, moved);
        drop(data);
        self.workspaces_changed.send(&());
        Ok(())
    }
}
