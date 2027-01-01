//! The list of the made-up workspaces.

use std::path::Path;

use futures::channel::mpsc::UnboundedReceiver;
use workspace::{
    Error, Store, Workspace, WorkspaceId, checked_name, folder_name, gathered,
    shifted,
};

use crate::{Data, FakeWorld, files};

/// Where it is in the list.
fn index_of(data: &Data, id: &WorkspaceId) -> Result<usize, Error> {
    let found = data.workspaces.iter().position(|(it, _)| it.id == *id);
    found.ok_or_else(|| Error::Unknown(id.clone()))
}

/// A new workspace over the folder, with the workspace of its main folder when it is a worktree.
fn new_over(
    data: &mut Data,
    folder: &Path,
    repository: Option<Workspace>,
) -> Result<Workspace, Error> {
    if data.workspaces.iter().any(|(it, _)| it.cwd == folder) {
        return Err(Error::Known(folder.to_path_buf()));
    }
    let main = repository.as_ref().map_or(folder, |it| &it.cwd);
    Ok(Workspace {
        id: WorkspaceId::new(data.new_id("workspace")),
        name: folder_name(folder),
        label: folder.display().to_string(),
        cwd: folder.to_path_buf(),
        main: main.to_path_buf(),
        repository: repository.map(|it| it.id),
        missing: false,
    })
}

impl Data {
    /// Puts the workspaces in this order.
    fn order_workspaces(&mut self, order: &[WorkspaceId]) {
        let place = |id: &WorkspaceId| order.iter().position(|it| it == id);
        self.workspaces.sort_by_key(|(it, _)| place(&it.id));
    }

    /// Each worktree stands right after its repository.
    pub(crate) fn gather_workspaces(&mut self) {
        let all = self.workspaces.iter().map(|(it, _)| it.clone());
        let order = gathered(all.collect()).into_iter().map(|it| it.id);
        self.order_workspaces(&order.collect::<Vec<_>>());
    }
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
        let workspace = new_over(&mut data, folder, None)?;
        data.files.push((folder.to_path_buf(), &files::UNKNOWN));
        drop(data);
        self.add_workspace_of_world(workspace.clone(), &[]);
        self.workspaces_changed.send(&());
        Ok(workspace)
    }

    fn add_worktree(&self, folder: &Path, main: &Path) -> Result<Workspace, Error> {
        let has_main = self.data().workspace_over(main).is_ok();
        if !has_main {
            self.add(main)?;
        }
        let mut data = self.answer();
        let repository = data.workspace_over(main);
        let repository = repository.map(|(it, _)| it.clone());
        let repository =
            repository.map_err(|_| Error::Missing(main.to_path_buf()))?;
        let workspace = new_over(&mut data, folder, Some(repository))?;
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

    fn remove(&self, id: &WorkspaceId) -> Result<Vec<Workspace>, Error> {
        let mut data = self.answer();
        index_of(&data, id)?;
        // A worktree is its own only by its id, a repository by that of its worktrees too.
        let goes = |it: &Workspace| it.id == *id || it.owner() == id;
        let all = data.workspaces.iter().map(|(it, _)| it);
        let removed = all.filter(|it| goes(it)).cloned().collect();
        data.workspaces.retain(|(it, _)| !goes(it));
        drop(data);
        self.workspaces_changed.send(&());
        Ok(removed)
    }

    fn shift(&self, id: &WorkspaceId, is_up: bool) -> Result<(), Error> {
        let mut data = self.answer();
        index_of(&data, id)?;
        let all = data.workspaces.iter().map(|(it, _)| it.clone());
        if let Some(order) = shifted(&all.collect::<Vec<_>>(), id, is_up) {
            data.order_workspaces(&order);
        }
        drop(data);
        self.workspaces_changed.send(&());
        Ok(())
    }
}
