//! When the files of a folder are others, told once for all that comes close together.

use std::collections::{HashMap, HashSet};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use events::Sender;
use fs::{Depth, Event, Report, Subscription, Watches};
use notify::EventKind;
use notify::event::ModifyKind;
use parking_lot::Mutex;

/// How long it waits for more after the first change.
const JOINED: Duration = Duration::from_millis(500);

/// The watch of the one folder that is worked over.
pub(crate) struct Watch {
    watches: Watches,
    changed: Sender<PathBuf>,
    wanted: Mutex<Option<PathBuf>>,
    /// Locked for the whole of a change, before `wanted`.
    watched: Mutex<Option<(PathBuf, Subscription)>>,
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

    /// This folder is to be watched from the next [`Self::settle`] on, in place of the one before.
    pub(crate) fn want(&self, cwd: Option<&Path>) {
        *self.wanted.lock() = cwd.map(Path::to_path_buf);
    }

    /// Watches the folder that is wanted now, if it is not watched yet. It waits for the system.
    pub(crate) fn settle(&self) {
        let mut watched = self.watched.lock();
        let wanted = self.wanted.lock().clone();
        if watched.as_ref().map(|(cwd, _)| cwd) == wanted.as_ref() {
            return;
        }
        *watched = None;
        let Some(cwd) = wanted else { return };
        match subscribe(&self.watches, &cwd, &self.changed) {
            Ok(subscription) => {
                // What came before is not known, and somebody can have read the files by then.
                self.changed.send(&cwd);
                *watched = Some((cwd, subscription));
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                tracing::debug!("{cwd:?} is not watched, it is not there: {error}");
            }
            Err(error) => tracing::warn!(
                "{cwd:?} could not be watched, its changes are not seen: {error:#}"
            ),
        }
    }
}

fn subscribe(
    watches: &Watches,
    cwd: &Path,
    changed: &Sender<PathBuf>,
) -> io::Result<Subscription> {
    let news = Arc::new(News::new(cwd, changed.clone()));
    watches.subscribe(cwd, Depth::All, move |report| match report {
        Report::Changed(event) => news.on_event(event),
        // What was missed says nothing of the next change: the watch goes on.
        Report::Missed => {}
    })
}

/// What has come and was not told yet.
#[derive(Default)]
struct Waiting {
    /// Something else than the copies.
    has_files: bool,
    /// The copies that saves make and remove, and whether each has just been made.
    copies: HashMap<PathBuf, bool>,
}

/// Joins the reports of one folder.
struct News {
    cwd: PathBuf,
    changed: Sender<PathBuf>,
    /// `None` while there is nothing to tell.
    waiting: Mutex<Option<Waiting>>,
    /// The copies of saves that have outlived them, so they are seen.
    copies_that_stay: Mutex<HashSet<PathBuf>>,
}

impl News {
    fn new(cwd: &Path, changed: Sender<PathBuf>) -> Self {
        Self {
            cwd: cwd.to_path_buf(),
            changed,
            waiting: Mutex::default(),
            copies_that_stay: Mutex::default(),
        }
    }

    /// Only what comes, goes or gets another name is news, a write is not.
    fn on_event(self: &Arc<Self>, event: Event) {
        let is_news = matches!(
            event.kind,
            EventKind::Create(_)
                | EventKind::Remove(_)
                | EventKind::Modify(ModifyKind::Name(_))
        );
        if !is_news {
            return;
        }
        let mut waiting = self.waiting.lock();
        let is_first = waiting.is_none();
        let waits = waiting.get_or_insert_default();
        let is_copies = !event.paths.is_empty()
            && event.paths.iter().all(|it| buffer::disk::is_copy(it));
        if is_copies {
            let is_made = event.kind.is_create();
            for path in event.paths {
                waits.copies.entry(path).or_insert(is_made);
            }
        } else {
            waits.has_files = true;
        }
        if is_first {
            let news = self.clone();
            thread::spawn(move || {
                thread::sleep(JOINED);
                news.tell();
            });
        }
    }

    fn tell(&self) {
        let Some(waiting) = self.waiting.lock().take() else {
            return;
        };
        let mut is_changed = waiting.has_files;
        // One that has come and gone since was never seen. macOS tells of a removal together with the
        // creation, however long ago that was.
        let mut stay = self.copies_that_stay.lock();
        for (path, is_made) in waiting.copies {
            let was_there = stay.remove(&path) || !is_made;
            let is_there = path.exists();
            is_changed |= was_there || is_there;
            if is_there {
                stay.insert(path);
            }
        }
        drop(stay);
        if is_changed {
            self.changed.send(&self.cwd);
        }
    }
}

#[cfg(test)]
mod tests {
    use notify::event::{CreateKind, DataChange, RemoveKind, RenameMode};

    use super::*;

    const MADE: EventKind = EventKind::Create(CreateKind::File);
    const REMOVED: EventKind = EventKind::Remove(RemoveKind::File);

    /// How many times it is told of the events of `path`, which come together.
    fn told(path: &Path, kinds: &[EventKind]) -> usize {
        let changed = Sender::default();
        let mut heard = changed.subscribe();
        let news = Arc::new(News::new(Path::new("/a"), changed));
        for kind in kinds {
            news.on_event(Event::new(*kind).add_path(path.to_path_buf()));
        }
        // Once nobody waits to tell more, the last sender is gone with the news.
        while Arc::strong_count(&news) > 1 {
            thread::sleep(Duration::from_millis(5));
        }
        std::iter::from_fn(|| heard.try_recv().ok()).count()
    }

    /// Each save makes one and removes it, and the folders are read again when it is told.
    #[test]
    fn a_copy_is_told_only_if_it_stays_or_was_there() {
        let folder = tempfile::tempdir().unwrap();
        let copy = folder.path().join("a.txt.aigent-copy");
        assert_eq!(told(&copy, &[MADE, REMOVED]), 0, "it came and went");
        assert_eq!(told(&copy, &[REMOVED]), 1, "it was there before");
        fs::write(&copy, "alpha").unwrap();
        assert_eq!(told(&copy, &[MADE]), 1, "it stays");
    }

    #[test]
    fn what_comes_together_is_told_once_and_a_write_is_not() {
        let file = Path::new("/a/b.txt");
        let written = EventKind::Modify(ModifyKind::Data(DataChange::Any));
        let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::Any));
        assert_eq!(told(file, &[MADE, written, renamed, REMOVED]), 1);
        assert_eq!(told(file, &[renamed]), 1);
        assert_eq!(told(file, &[written]), 0);
        // The folder of git can be shown too.
        assert_eq!(told(Path::new("/a/.git/objects/ab"), &[MADE]), 1);
    }
}
