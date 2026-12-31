//! When the worktrees of the workspace in sight are others.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use events::Sender;
use fs::Watches;
use git::Scope;
use parking_lot::Mutex;

use crate::repository::{self, Found};

/// The watch of the one repository whose worktrees are in sight.
pub(crate) struct Watch {
    watches: Watches,
    changed: Sender<PathBuf>,
    wanted: Mutex<Option<PathBuf>>,
    /// Locked for the whole of a change, before `wanted`.
    watched: Mutex<Option<(PathBuf, git::Watch)>>,
}

impl Watch {
    pub fn new(watches: Watches, changed: Sender<PathBuf>) -> Self {
        Self {
            watches,
            changed,
            wanted: Mutex::default(),
            watched: Mutex::default(),
        }
    }

    /// The repository of this folder is to be watched from the next [`Self::settle`] on, in place of the one
    /// before.
    pub(crate) fn want(&self, main: Option<&Path>) {
        *self.wanted.lock() = main.map(Path::to_path_buf);
    }

    /// The same before the worktrees of `main` are read, so that no change is missed after that.
    pub(crate) fn settle_for(&self, main: &Path) {
        let is_wanted = self.wanted.lock().as_deref() == Some(main);
        if is_wanted {
            self.settle();
        }
    }

    /// Watches the folder that is wanted now, if it is not watched yet. It waits for the system.
    pub(crate) fn settle(&self) {
        let mut watched = self.watched.lock();
        let wanted = self.wanted.lock().clone();
        if watched.as_ref().map(|(main, _)| main) == wanted.as_ref() {
            return;
        }
        *watched = None;
        let Some(main) = wanted else { return };
        match self.start(&main) {
            Ok(watch) => *watched = Some((main, watch)),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                tracing::debug!("{main:?} is not watched, it is not there: {error}");
            }
            Err(error) => tracing::warn!(
                "{main:?} could not be watched, its worktrees can be old: {error:#}"
            ),
        }
    }

    fn start(&self, main: &Path) -> io::Result<git::Watch> {
        // Those the window could be told of last.
        let known = Arc::new(Mutex::new(Vec::new()));
        // What changes now is compared with what is known at the end of this.
        let mut first = known.lock();
        let looking = known.clone();
        let (cwd, changed) = (main.to_path_buf(), self.changed.clone());
        // Whatever has changed in the repository or among the files, a worktree can have come or gone.
        let look = move || {
            let mut known = looking.lock();
            let now = worktrees_of(&cwd);
            if now != *known {
                *known = now;
                changed.send(&cwd);
            }
        };
        let watch = git::Watch::start(&self.watches, main, Scope::Files, look)?;
        *first = worktrees_of(main);
        Ok(watch)
    }
}

fn worktrees_of(cwd: &Path) -> Vec<Found> {
    repository::list(cwd).unwrap_or_else(|error| {
        // Who asks for the list gets the error, here it is only not told that it has changed.
        tracing::debug!("the worktrees are not known: {error}");
        Vec::new()
    })
}
