//! Where in a project something runs.

use std::path::PathBuf;

use domain::{
    BackendError, ProjectId, Result, Thread, WorkspaceId, WorktreeId, main_thread,
};

use crate::LocalBackend;

impl LocalBackend {
    /// The folder for a run in the project: its worktree, or the main one of the workspace.
    pub(crate) fn folder_of_run(
        &self,
        workspace: &WorkspaceId,
        project: &ProjectId,
        worktree: Option<&WorktreeId>,
    ) -> Result<PathBuf> {
        let main = self.workspaces.find(workspace)?.cwd;
        let project = self.projects.find(project)?;
        if project.main != main {
            return Err(BackendError::refused(
                "The project belongs to another workspace",
            ));
        }
        if project.archived {
            return Err(BackendError::refused("The project is archived"));
        }
        let Some(id) = worktree else {
            return Ok(main);
        };
        let found = self.worktrees.find(&main, id)?;
        if found.project != Some(project.id) {
            return Err(BackendError::refused(
                "The worktree belongs to another project",
            ));
        }
        Ok(found.cwd)
    }

    pub(crate) fn thread_of_worktree(
        &self,
        workspace: &WorkspaceId,
        id: &WorktreeId,
    ) -> Result<Thread> {
        let threads = self.threads("thread of a worktree")?;
        let row = self.workspaces.find(workspace)?;
        let worktree = self.worktrees.find(&row.cwd, id)?;
        // Two clicks are to make one thread.
        let _one = self.making_thread.lock();
        let known = threads.list(&row.id, &row.cwd)?.items;
        if let Some(thread) = main_thread(&worktree, &known) {
            return Ok(thread.clone());
        }
        if worktree.missing {
            return Err(BackendError::refused(
                "The folder of the worktree is missing and it has no thread",
            ));
        }
        Ok(threads.create(&row.id, &worktree.cwd))
    }
}
