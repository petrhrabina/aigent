//! When the worktrees of a folder are others.

use std::path::{Path, PathBuf};

use events::Sender;
use root::Listener;
use rpc::core::CoreNotification;

use crate::repository::{self, Found};

/// Looks at the worktrees whenever the proxy of a folder says that something in it has changed.
pub(crate) struct Watch {
    cwd: PathBuf,
    changed: Sender<PathBuf>,
    /// Those the window could be told of last.
    known: Vec<Found>,
}

impl Watch {
    pub fn new(cwd: PathBuf, changed: Sender<PathBuf>) -> Self {
        Self {
            known: worktrees_of(&cwd),
            cwd,
            changed,
        }
    }
}

impl Listener for Watch {
    /// Whatever has changed in the repository or among the files, a worktree can have come or gone.
    fn hear(&mut self, message: &CoreNotification) {
        if !matches!(
            message,
            CoreNotification::WorkspaceFileChange
                | CoreNotification::PatchesChanged {}
        ) {
            return;
        }
        let now = worktrees_of(&self.cwd);
        if now != self.known {
            self.known = now;
            self.changed.send(&self.cwd);
        }
    }
}

fn worktrees_of(cwd: &Path) -> Vec<Found> {
    repository::list(cwd).unwrap_or_else(|error| {
        // Who asks for the list gets the error, here it is only not told that it has changed.
        tracing::debug!("the worktrees are not known: {}", error.message);
        Vec::new()
    })
}
