//! When the files of a folder are others, told once for all that comes close together.

use std::collections::{HashMap, HashSet};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use events::Sender;
use fs::{Depth, Quiet, Report, Subscription, Watches};
use notify::EventKind;
use notify::event::ModifyKind;
use parking_lot::Mutex;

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
    let news = News::new(cwd, changed.clone());
    watches.subscribe(cwd, Depth::All, move |report| news.on_report(report))
}

/// What waits to be told.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum What {
    /// Something else than the copies.
    Files,
    /// The copies that saves make and remove. A save of a large file takes longer than the quiet.
    Copies,
}

/// Joins the reports of one folder.
struct News {
    copies: Arc<Copies>,
    joined: Quiet<What>,
}

impl News {
    fn new(cwd: &Path, changed: Sender<PathBuf>) -> Self {
        let copies = Arc::new(Copies::default());
        let (cwd, waiting) = (cwd.to_path_buf(), copies.clone());
        let tell = move |what| {
            if what == What::Files || waiting.are_seen() {
                changed.send(&cwd);
            }
        };
        Self {
            copies,
            joined: Quiet::new(tell),
        }
    }

    /// Only what comes, goes or gets another name is news, a write is not. When the system has not told of
    /// some changes, anything can be another.
    fn on_report(&self, report: Report) {
        let event = match report {
            Report::Changed(event) => event,
            Report::Missed => return self.joined.report(What::Files),
        };
        let is_news = matches!(
            event.kind,
            EventKind::Create(_)
                | EventKind::Remove(_)
                | EventKind::Modify(ModifyKind::Name(_))
        );
        if !is_news {
            return;
        }
        let is_copies = !event.paths.is_empty()
            && event.paths.iter().all(|it| buffer::disk::is_copy(it));
        if is_copies {
            self.copies.add(event.paths, event.kind.is_create());
            self.joined.report_late(What::Copies);
        } else {
            self.joined.report(What::Files);
        }
    }
}

/// The copies that saves make and remove.
#[derive(Default)]
struct Copies {
    /// Those of which nothing was told yet, and whether each has just been made.
    waiting: Mutex<HashMap<PathBuf, bool>>,
    /// Those that have outlived their saves, so they are seen.
    that_stay: Mutex<HashSet<PathBuf>>,
}

impl Copies {
    fn add(&self, paths: Vec<PathBuf>, is_made: bool) {
        let mut waiting = self.waiting.lock();
        for path in paths {
            waiting.entry(path).or_insert(is_made);
        }
    }

    /// Whether one of those that wait is there now, or was before. One that has come and gone since was
    /// never seen. macOS tells of a removal together with the creation, however long ago that was.
    fn are_seen(&self) -> bool {
        let waiting = std::mem::take(&mut *self.waiting.lock());
        let mut stay = self.that_stay.lock();
        let mut are_seen = false;
        for (path, is_made) in waiting {
            let was_there = stay.remove(&path) || !is_made;
            let is_there = path.exists();
            are_seen |= was_there || is_there;
            if is_there {
                stay.insert(path);
            }
        }
        are_seen
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use fs::Event;
    use futures::channel::mpsc::UnboundedReceiver;
    use notify::event::{CreateKind, DataChange, RemoveKind, RenameMode};

    use super::*;

    const MADE: EventKind = EventKind::Create(CreateKind::File);
    const REMOVED: EventKind = EventKind::Remove(RemoveKind::File);

    /// Longer than anything waits to be told.
    const ALL: Duration = Duration::from_millis(900);

    fn news() -> (News, UnboundedReceiver<PathBuf>) {
        let changed = Sender::default();
        let heard = changed.subscribe();
        (News::new(Path::new("/a"), changed), heard)
    }

    fn event(path: &Path, kind: EventKind) -> Report {
        Report::Changed(Event::new(kind).add_path(path.to_path_buf()))
    }

    fn count(heard: &mut UnboundedReceiver<PathBuf>) -> usize {
        thread::sleep(ALL);
        std::iter::from_fn(|| heard.try_recv().ok()).count()
    }

    /// How many times it is told of the events of `path`, which come together.
    fn told(path: &Path, kinds: &[EventKind]) -> usize {
        let (news, mut heard) = news();
        for kind in kinds {
            news.on_report(event(path, *kind));
        }
        count(&mut heard)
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

    /// A large file is written for longer than the quiet after a change.
    #[test]
    fn a_copy_of_a_long_save_is_not_told() {
        let folder = tempfile::tempdir().unwrap();
        let copy = folder.path().join("a.txt.aigent-copy");
        let (news, mut heard) = news();
        fs::write(&copy, "alpha").unwrap();
        news.on_report(event(&copy, MADE));
        thread::sleep(Duration::from_millis(200));
        fs::remove_file(&copy).unwrap();
        news.on_report(event(&copy, REMOVED));
        assert_eq!(count(&mut heard), 0);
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

    /// Anything can be another after them.
    #[test]
    fn changes_that_the_system_has_missed_are_told() {
        let (news, mut heard) = news();
        news.on_report(Report::Missed);
        assert_eq!(count(&mut heard), 1);
    }

    #[test]
    fn a_change_is_told_soon_and_a_flood_a_few_times() {
        let (news, heard) = news();
        let (sender, told) = mpsc::channel();
        thread::spawn(move || {
            let heard = futures::executor::block_on_stream(heard);
            heard.for_each(|_| sender.send(()).unwrap());
        });
        let file = Path::new("/a/b.txt");
        // It is 50 ms on a computer at rest, and a busy one can be late with some of them.
        let is_soon = (0..20).any(|_| {
            let started = Instant::now();
            news.on_report(event(file, MADE));
            told.recv().unwrap();
            started.elapsed() < Duration::from_millis(300)
        });
        assert!(is_soon);

        let started = Instant::now();
        for _ in 0..200 {
            news.on_report(event(file, MADE));
            thread::sleep(Duration::from_millis(5));
        }
        let halves = started.elapsed().as_millis() / 500;
        thread::sleep(ALL);
        drop(news);
        let most = usize::try_from(halves).unwrap() * 3 + 3;
        let count = told.iter().count();
        assert!((1..=most).contains(&count), "it was told {count} times");
    }
}
