//! Which files are open, in all folders together: whose turn it is on the disk when one file is open more
//! than once, and what other programs do to the files.

use std::collections::HashMap;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Weak};

use buffer::BufferId;
use fs::{Depth, Quiet, Report, Subscription, Watches};
use parking_lot::{Mutex, MutexGuard};

use crate::queue::{Job, NoAnswer, Queue};

/// All openings of files.
pub(crate) struct Openings {
    list: Arc<List>,
    watches: Watches,
    /// Has the files looked at whose reports have ended.
    changed: Arc<Quiet<PathBuf>>,
    /// The watches of the folders with an open file: a file can come and go with its folder.
    folders: Mutex<HashMap<PathBuf, Weak<Subscription>>>,
}

#[derive(Default)]
struct List(Mutex<Vec<Opening>>);

struct Opening {
    id: BufferId,
    path: PathBuf,
    /// The path without links, the same one for all ways to the file.
    real: PathBuf,
    turn: Arc<Mutex<()>>,
    queue: Queue,
}

impl List {
    /// Has the open file looked at, or all that are in the folder.
    fn look(&self, path: &Path) {
        for opening in &*self.0.lock() {
            if opening.path.starts_with(path)
                && opening.queue.send(Job::Look).is_err()
            {
                tracing::trace!("a file was closed when it has changed");
            }
        }
    }
}

/// The place of one opening among the others, until it is dropped.
pub(crate) struct Place {
    id: BufferId,
    list: Arc<List>,
    turn: Arc<Mutex<()>>,
}

impl Place {
    /// Nobody else who has the same file open reads or writes it until this is dropped.
    pub(crate) fn turn(&self) -> MutexGuard<'_, ()> {
        self.turn.lock()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.list.0.lock().retain(|it| it.id != self.id);
    }
}

impl Openings {
    pub(crate) fn new(watches: Watches) -> Self {
        let list = Arc::<List>::default();
        let looked = list.clone();
        Self {
            list,
            watches,
            changed: Arc::new(Quiet::new(move |path: PathBuf| looked.look(&path))),
            folders: Mutex::default(),
        }
    }

    /// One more opening of the file, whose thread hears of the changes by `queue`. Waits until the
    /// others of the same file have done what they were asked for: one that was just closed can still
    /// save it.
    pub(crate) fn enter(
        &self,
        id: BufferId,
        path: &Path,
        queue: Queue,
    ) -> Result<Place, NoAnswer> {
        let real = fs::without_links(path);
        let (place, others) = {
            let mut openings = self.list.0.lock();
            let same = openings.iter().filter(|it| it.real == real);
            let turn = same.clone().next().map(|it| it.turn.clone());
            let others: Vec<_> = same.map(|it| it.queue.clone()).collect();
            let turn = turn.unwrap_or_default();
            openings.push(Opening {
                id,
                path: path.to_path_buf(),
                real,
                turn: turn.clone(),
                queue,
            });
            let list = self.list.clone();
            (Place { id, list, turn }, others)
        };
        for other in others {
            other.wait()?;
        }
        Ok(place)
    }

    /// Watches the file of the folder `cwd`, which need not be there.
    pub(crate) fn watch(&self, cwd: &Path, path: &Path) -> Watch {
        let folder = path.starts_with(cwd).then(|| self.folder(cwd));
        let mut watch = Watch {
            watches: self.watches.clone(),
            changed: self.changed.clone(),
            path: path.to_path_buf(),
            in_folder: folder.is_some().then(|| cwd.to_path_buf()),
            _folder: folder.flatten(),
            own: None,
        };
        watch.renew();
        watch
    }

    /// The watch of the folder, one for all its open files. `None` when it cannot be watched.
    fn folder(&self, cwd: &Path) -> Option<Arc<Subscription>> {
        let mut folders = self.folders.lock();
        folders.retain(|_, watch| watch.strong_count() > 0);
        if let Some(watch) = folders.get(cwd).and_then(Weak::upgrade) {
            return Some(watch);
        }
        let (changed, folder) = (self.changed.clone(), cwd.to_path_buf());
        let heard = move |report| {
            for path in come_or_gone(report, &folder) {
                changed.report(path);
            }
        };
        let watch = or_log(cwd, self.watches.subscribe(cwd, Depth::All, heard))?;
        let watch = Arc::new(watch);
        folders.insert(cwd.to_path_buf(), Arc::downgrade(&watch));
        Some(watch)
    }
}

/// The watch of one open file.
pub(crate) struct Watch {
    watches: Watches,
    changed: Arc<Quiet<PathBuf>>,
    path: PathBuf,
    /// The folder that it is of, when it is in it.
    in_folder: Option<PathBuf>,
    _folder: Option<Arc<Subscription>>,
    /// Of the file, or of the folder that one outside of the folder is awaited in.
    own: Option<Subscription>,
}

impl Watch {
    /// Watches the file again once it has come or gone. For one that is gone the nearest folder above it
    /// is watched, unless the watch of the folder it is of tells of it.
    pub(crate) fn renew(&mut self) {
        // What it was has to end first.
        self.own = None;
        if self.path.exists() {
            self.own = self.subscribe(&self.path);
            return;
        }
        let folder = folder_to_await_in(&self.path);
        if let Some(cwd) = &self.in_folder
            && !folder.is_some_and(|it| leads_out(it, cwd))
        {
            return;
        }
        self.own = folder.and_then(|it| self.subscribe(it));
        // It can have come before the folder was watched.
        if self.path.exists() {
            self.changed.report(self.path.clone());
        }
    }

    fn subscribe(&self, path: &Path) -> Option<Subscription> {
        let (changed, asked) = (self.changed.clone(), path.to_path_buf());
        let heard = move |report| match report {
            Report::Changed(event) => {
                for path in event.paths {
                    changed.report(path);
                }
            }
            Report::Missed => changed.report(asked.clone()),
        };
        or_log(path, self.watches.subscribe(path, Depth::Files, heard))
    }
}

/// Whether a link on the way to `path` leads out of the folder that it is in. Nothing behind such a link is
/// reported by the watch of the folder.
fn leads_out(path: &Path, folder: &Path) -> bool {
    path.starts_with(folder)
        && !fs::without_links(path).starts_with(fs::without_links(folder))
}

/// The nearest folder above `path` that is there. On macOS a watched folder reports all that is
/// below it, so none right under the root is taken, except the file's own.
fn folder_to_await_in(path: &Path) -> Option<&Path> {
    let folder = path.ancestors().skip(1).find(|folder| folder.is_dir())?;
    let is_own = path.parent() == Some(folder);
    let depth = folder
        .components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .count();
    (is_own || depth > 1).then_some(folder)
}

/// What of the open files can be another after a report of their folder: only what came, went or has
/// another name, as an open file has its own watch. A folder that is moved says nothing of the files in it.
fn come_or_gone(report: Report, folder: &Path) -> Vec<PathBuf> {
    use notify::{EventKind, event::ModifyKind};
    match report {
        Report::Changed(event)
            if matches!(
                event.kind,
                EventKind::Create(_)
                    | EventKind::Remove(_)
                    | EventKind::Modify(ModifyKind::Name(_))
            ) =>
        {
            event.paths
        }
        Report::Changed(_) => Vec::new(),
        // Any of them, so all that are open in it are looked at.
        Report::Missed => vec![folder.to_path_buf()],
    }
}

/// `None` when the path cannot be watched, so its changes are not seen.
fn or_log(path: &Path, watch: io::Result<Subscription>) -> Option<Subscription> {
    match watch {
        Ok(watch) => Some(watch),
        // It can go just before.
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::debug!(%error, "{path:?} is not watched, it is not there");
            None
        }
        Err(error) => {
            tracing::warn!(
                "{path:?} could not be watched, its changes are not seen: {error:#}"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_gone_is_awaited_in_no_folder_right_under_the_root() {
        let folder = tempfile::tempdir().unwrap();
        let awaited = |path: &str| {
            let path = folder.path().join(path);
            let found = folder_to_await_in(&path).map(Path::to_path_buf);
            (found, folder.path().to_path_buf())
        };
        let (found, there) = awaited("a.txt");
        assert_eq!(found, Some(there));
        let (found, there) = awaited("not/there/a.txt");
        assert_eq!(found, Some(there));
        let root = folder.path().ancestors().last().unwrap();
        let far = root.join("lapce-not-there/deep/a.txt");
        assert_eq!(folder_to_await_in(&far), None);
        assert_eq!(folder_to_await_in(&root.join("a.txt")), Some(root));
        let under_root = root.join("usr/lapce-not-there/a.txt");
        assert_eq!(folder_to_await_in(&under_root), None);
    }

    #[test]
    fn the_files_of_a_folder_share_its_watch_until_the_last_is_closed() {
        let folder = tempfile::tempdir().unwrap();
        let openings = Openings::new(Watches::new().unwrap());
        let [first, second] =
            [(); 2].map(|()| openings.folder(folder.path()).unwrap());
        assert!(Arc::ptr_eq(&first, &second));
        let watch = Arc::downgrade(&first);
        drop((first, second));
        assert!(watch.upgrade().is_none());

        let (queue, _jobs) = Queue::new();
        let (id, path) = (BufferId::next(), folder.path().join("a.txt"));
        let place = openings.enter(id, &path, queue).unwrap();
        assert_eq!(openings.list.0.lock().len(), 1);
        drop(place);
        assert!(openings.list.0.lock().is_empty());
    }

    #[test]
    fn all_open_files_are_looked_at_after_changes_that_were_missed() {
        use notify::{Event, EventKind, event::*};
        let (workspace, file) = (Path::new("/a"), Path::new("/a/b.txt"));
        let looked = |report| come_or_gone(report, workspace);
        assert_eq!(looked(Report::Missed), [workspace]);
        let told = |kind| {
            let event = Event::new(kind).add_path(file.to_path_buf());
            looked(Report::Changed(event))
        };
        assert_eq!(told(EventKind::Remove(RemoveKind::File)), [file]);
        let written = EventKind::Modify(ModifyKind::Any);
        assert!(told(written).is_empty(), "it has its own watch");

        // The folder is told, and each file that is open in it hears of it.
        let list = List::default();
        let opened = ["/a/b.txt", "/a/c/d.txt", "/ab.txt"].map(|path| {
            let (queue, jobs) = Queue::new();
            list.0.lock().push(Opening {
                id: BufferId::next(),
                path: path.into(),
                real: path.into(),
                turn: Arc::default(),
                queue,
            });
            jobs
        });
        list.look(workspace);
        assert_eq!(opened.map(|jobs| jobs.len()), [1, 1, 0]);
    }
}
