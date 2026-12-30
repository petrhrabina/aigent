//! The main thread of a worktree.

use domain::{BackendError, Result, Thread, WorkspaceId, WorktreeId, main_thread};

use crate::LocalBackend;

impl LocalBackend {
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
