//! git over the repositories on the disk, with the state of each folder that somebody uses.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use buffer::OpenFiles;
use events::Sender;
use fs::Watches;
use futures::channel::mpsc::UnboundedReceiver;
use parking_lot::Mutex;
use process::Environment;

use crate::folder::{Folder, Queue};
use crate::patch::{self, path_from};
use crate::read::State;
use crate::{
    Change, Changed, Error, LineChange, Patch, Repositories, Status,
    WorkspaceRepository, write,
};

/// The repositories on the disk. Reads wait for nobody. Changes of one repository go one after another.
///
/// A folder is in use from the first question about it until [`Self::watch_only`] or [`Self::close`]
/// says otherwise. Meanwhile it is watched, its state is read only after a change, and that it is another
/// is told.
pub struct LocalRepositories {
    watches: Watches,
    /// What is written and not saved is compared too.
    open_files: OpenFiles,
    /// For git and the hooks of the user.
    environment: Environment,
    events: Sender<Changed>,
    folders: Mutex<HashMap<PathBuf, Arc<Folder>>>,
    /// By git's own folder, which each worktree has one of: what is staged in one is nothing to the others.
    queues: Mutex<HashMap<PathBuf, Arc<Queue>>>,
}

impl LocalRepositories {
    /// Hears of the changes by `watches`. What changes a repository waits until the `environment` is known:
    /// the hooks and the programs that sign and filter need it.
    #[must_use]
    pub fn new(
        watches: Watches,
        open_files: OpenFiles,
        environment: Environment,
    ) -> Self {
        Self {
            watches,
            open_files,
            environment,
            events: Sender::default(),
            folders: Mutex::default(),
            queues: Mutex::default(),
        }
    }

    /// Nobody uses other folders than these any more. It does not wait.
    pub fn watch_only(&self, folders: &[PathBuf]) {
        let left = self.take_out(|cwd| !folders.iter().any(|it| it == cwd));
        if !left.is_empty() {
            // The end of a watch waits for the system.
            thread::spawn(move || drop(left));
        }
    }

    /// Nobody uses the folder, nor those inside it, as it is about to go.
    pub fn close(&self, folder: &Path) {
        drop(self.take_out(|cwd| cwd.starts_with(folder)));
    }

    fn take_out(&self, is_left: impl Fn(&Path) -> bool) -> Vec<Arc<Folder>> {
        let mut folders = self.folders.lock();
        let left = folders.extract_if(|cwd, _| is_left(cwd));
        left.map(|(_, folder)| folder).collect()
    }

    fn folder(&self, cwd: &Path) -> Arc<Folder> {
        let mut folders = self.folders.lock();
        let folder = folders.entry(cwd.to_path_buf()).or_insert_with(|| {
            let (watches, events) = (self.watches.clone(), self.events.clone());
            Arc::new(Folder::new(cwd, watches, events))
        });
        folder.clone()
    }

    /// The lines of the file that the last commit does not have so, in its text of now when it is open.
    /// `None` when git does not know of the file.
    ///
    /// # Errors
    ///
    /// Those of [`Repositories::diff`].
    pub fn line_changes(
        &self,
        cwd: &Path,
        path: &Path,
    ) -> Result<Option<Vec<LineChange>>, Error> {
        let path = fs::plain(path);
        let folder = self.folder(cwd);
        folder.follow(&path);
        let known = folder.known()?;
        let text = self.open_files.text(&path);
        patch::line_changes(cwd, &known.diffs, &path, text.as_ref()).map_err(
            |error| {
                let what = format!("{} cannot be compared", path.display());
                Error::of(&what, &error)
            },
        )
    }

    fn queue(&self, cwd: &Path) -> Result<Arc<Queue>, Error> {
        let repository = WorkspaceRepository::find(cwd)?;
        let key = repository.map_or_else(|| cwd.into(), |it| it.git_folders().0);
        Ok(self.queues.lock().entry(key).or_default().clone())
    }

    /// Changes the repository of the folder once those who came before have ended, and waits as long as it
    /// takes. The new state is known before it returns, also after a failure, as a hook can have changed
    /// files before it.
    fn change(
        &self,
        cwd: &Path,
        failure: &str,
        change: impl FnOnce(&Environment) -> anyhow::Result<()>,
    ) -> Result<(), Error> {
        if !cwd.is_dir() {
            return Err(Error::NoFolder(cwd.to_path_buf()));
        }
        let queue = self.queue(cwd)?;
        let turn = queue.turn();
        self.environment.wait();
        let changed = change(&self.environment);
        drop(turn);
        self.folder(cwd).changed();
        changed.map_err(|error| Error::of(failure, &error))
    }
}

impl Repositories for LocalRepositories {
    fn changed(&self) -> UnboundedReceiver<Changed> {
        self.events.subscribe()
    }

    fn status(&self, cwd: &Path) -> Result<Status, Error> {
        Ok(status(cwd, &*self.folder(cwd).known()?))
    }

    fn diff(&self, cwd: &Path, path: Option<&str>) -> Result<Patch, Error> {
        let file = path.map(|path| fs::plain(&cwd.join(path)));
        let folder = self.folder(cwd);
        if let Some(file) = &file {
            folder.follow(file);
        }
        let known = folder.known()?;
        let patch =
            patch::patch(cwd, &known.diffs, file.as_deref(), &self.open_files);
        patch.map_err(|error| {
            let of = path.unwrap_or("all changes");
            Error::of(&format!("The diff of {of} cannot be read"), &error)
        })
    }

    fn set_staged(
        &self,
        cwd: &Path,
        paths: &[String],
        is_staged: bool,
    ) -> Result<(), Error> {
        let paths = paths_in(cwd, paths);
        self.change(cwd, "The changes were not staged", |environment| {
            write::stage(cwd, &paths, is_staged, environment)
        })
    }

    fn commit(&self, cwd: &Path, message: &str) -> Result<(), Error> {
        let message = message.trim();
        if message.is_empty() {
            return Err(Error::refused("A commit needs a message"));
        }
        self.change(cwd, "The commit was not made", |environment| {
            write::commit(cwd, message, environment)
        })
    }

    fn throw_away(&self, cwd: &Path, paths: &[String]) -> Result<(), Error> {
        let paths = paths_in(cwd, paths);
        self.change(cwd, "The changes were not thrown away", |environment| {
            write::throw_away(cwd, &paths, environment)
        })
    }
}

/// The full paths. One can lead out of the folder, to the rest of the repository.
fn paths_in(cwd: &Path, paths: &[String]) -> Vec<PathBuf> {
    let paths = paths.iter();
    paths.map(|path| fs::plain(&cwd.join(path))).collect()
}

fn status(cwd: &Path, state: &State) -> Status {
    let changes = state.diffs.iter().zip(&state.states);
    let changes = changes.filter_map(|(diff, state)| {
        let old = diff.old_path().map(|old| path_from(cwd, old));
        let (Some(path), None | Some(Some(_))) = (path_from(cwd, diff.path()), &old)
        else {
            tracing::warn!("{diff:?} is left out, its name is no text");
            return None;
        };
        Some(Change {
            path,
            old_path: old.flatten(),
            kind: diff.kind(),
            staged: state.staged,
            lines: state.lines,
        })
    });
    Status {
        branch: state.branch.clone(),
        is_detached: state.is_detached,
        operation: state.operation,
        changes: changes.collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read::{ChangeState, FileDiff};
    use crate::{ChangeKind, LineCounts, Staged};

    #[test]
    fn the_paths_of_a_status_are_from_the_folder() {
        let known = State {
            branch: Some("main".into()),
            diffs: vec![
                FileDiff::Modified("/repo/app/src/a.rs".into()),
                FileDiff::Added("/repo/README.md".into()),
                FileDiff::Renamed {
                    old: "/repo/app/old.rs".into(),
                    new: "/repo/lib/new.rs".into(),
                    edited: true,
                },
            ],
            states: vec![
                ChangeState {
                    staged: Staged::Partly,
                    lines: Some(LineCounts {
                        added: 1,
                        removed: 2,
                    }),
                },
                ChangeState::default(),
                ChangeState::default(),
            ],
            ..State::default()
        };
        let status = status(Path::new("/repo/app"), &known);
        assert_eq!(status.branch.as_deref(), Some("main"));
        let changes = status.changes.iter();
        let changes =
            changes.map(|it| (it.path.as_str(), it.kind, it.old_path.as_deref()));
        assert_eq!(
            changes.collect::<Vec<_>>(),
            [
                ("src/a.rs", ChangeKind::Modified, None),
                ("../README.md", ChangeKind::Added, None),
                ("../lib/new.rs", ChangeKind::Renamed, Some("old.rs")),
            ]
        );
        let first = &status.changes[0];
        assert_eq!(first.staged, Staged::Partly);
        let lines = LineCounts {
            added: 1,
            removed: 2,
        };
        assert_eq!(first.lines, Some(lines));
        assert_eq!(status.changes[1].lines, None);
    }
}
