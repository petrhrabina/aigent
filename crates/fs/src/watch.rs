//! What other programs change in files and folders.
//!
//! [`Watches`] is the only mechanism: who subscribes for a path shares the watch of the system with all
//! who have asked for it, or for a folder above it. [`watch`] is a set of its own for who needs nothing
//! but the paths.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::{self, ThreadId};

use crossbeam_channel::{Receiver, Sender, unbounded};
use notify::event::{ModifyKind, RenameMode};
use notify::{
    EventKind, RecommendedWatcher, RecursiveMode, Watcher, recommended_watcher,
};
use parking_lot::Mutex;

pub use notify::Event;

/// How much of a folder is watched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    /// What is right in it. For a file it is the file.
    Files,
    /// The folders in it too, however deep.
    All,
}

/// What a subscriber is told.
#[derive(Clone, Debug)]
pub enum Report {
    /// Something under its path was made, removed, renamed or written. The paths of the event are named
    /// as the subscriber has asked, so through the links of its path.
    Changed(Event),
    /// The system has not told of some changes, so anything can be another.
    Missed,
}

type Heard = Box<dyn Fn(Report) + Send>;

/// One who has asked for a path.
struct Subscriber {
    /// The path as it was given, which can go through a link.
    asked: PathBuf,
    /// The same path without links. The system names it so in its reports.
    path: PathBuf,
    depth: Depth,
    /// `None` once it has unsubscribed. It is locked while a report is told.
    heard: Mutex<Option<Heard>>,
}

impl Subscriber {
    fn wants(&self, event: &Event) -> bool {
        match &event.kind {
            // The first path is where it was, the second where it is.
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
                event.paths.len() == 2
                    && event.paths.iter().any(|path| self.applies_to(path))
            }
            EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(_) => {
                matches!(&event.paths[..], [path] if self.applies_to(path))
            }
            _ => false,
        }
    }

    fn applies_to(&self, path: &Path) -> bool {
        path.starts_with(&self.path)
            && (self.depth == Depth::All
                || self.path == path
                || path.parent() == Some(self.path.as_path()))
    }

    /// The event with the paths under [`path`](Self::path) named as the subscriber has asked. Others, such
    /// as the other end of a move, stay.
    fn as_asked(&self, event: &Event) -> Event {
        let named = |path: &PathBuf| match path.strip_prefix(&self.path) {
            // Name by name: nothing below, joined as a whole, would add a separator.
            Ok(below) => self.asked.iter().chain(below).collect(),
            Err(_) => path.clone(),
        };
        Event {
            paths: event.paths.iter().map(named).collect(),
            ..event.clone()
        }
    }
}

/// What the system was asked for.
struct System {
    /// Where the watchers send what the system tells them.
    reports: Sender<notify::Result<Event>>,
    asked: Vec<Asked>,
}

/// One path that the system watches. Each has a watcher of its own: on macOS one for all of them would
/// begin anew with each path that comes or goes, and what changes meanwhile would never be told.
struct Asked {
    path: PathBuf,
    depth: Depth,
    _watcher: RecommendedWatcher,
}

impl System {
    fn watch(&self, path: &Path, depth: Depth) -> notify::Result<Asked> {
        let reports = self.reports.clone();
        let mut watcher = recommended_watcher(move |report| {
            if reports.send(report).is_err() {
                tracing::debug!("a report of files came at the end of their watch");
            }
        })?;
        let mode = match depth {
            Depth::Files => RecursiveMode::NonRecursive,
            Depth::All => RecursiveMode::Recursive,
        };
        watcher.watch(path, mode)?;
        Ok(Asked {
            path: path.to_path_buf(),
            depth,
            _watcher: watcher,
        })
    }

    /// Asks for the watches that are missing, of a path that no watch covers and a deeper one where a
    /// subscriber needs more than the path has, and only then ends those that nobody needs: so there is
    /// no time without a watch. Returns what the system has refused.
    fn settle(
        &mut self,
        wanted: &[(PathBuf, Depth)],
    ) -> Vec<(PathBuf, notify::Error)> {
        let is_wanted =
            |asked: &Asked| wanted.iter().any(|(path, _)| *path == asked.path);
        let mut refused = Vec::new();
        for (path, depth) in wanted {
            let own = self.asked.iter().position(|it| it.path == *path);
            let is_enough = |own: usize| {
                *depth == Depth::Files || self.asked[own].depth == Depth::All
            };
            let is_covered = || {
                self.asked.iter().any(|it| {
                    it.depth == Depth::All
                        && it.path != *path
                        && path.starts_with(&it.path)
                        && is_wanted(it)
                })
            };
            if own.is_some_and(is_enough) || is_covered() {
                continue;
            }
            match (self.watch(path, *depth), own) {
                (Ok(watch), Some(own)) => self.asked[own] = watch,
                (Ok(watch), None) => self.asked.push(watch),
                (Err(error), _) => refused.push((path.clone(), error)),
            }
        }
        self.asked.retain(is_wanted);
        refused
    }
}

struct Shared {
    /// Locked for the whole of a change of the subscribers, and before them.
    system: Mutex<System>,
    /// The thread that tells the reports has them too, and nothing else, so it ends with the watcher.
    subscribers: Arc<Mutex<Vec<Arc<Subscriber>>>>,
    /// The thread that tells the reports.
    teller: ThreadId,
}

impl Shared {
    /// Asks the system for what the subscribers need now.
    fn settle(&self, system: &mut System) -> Vec<(PathBuf, notify::Error)> {
        let wanted: Vec<_> = self
            .subscribers
            .lock()
            .iter()
            .map(|it| (it.path.clone(), it.depth))
            .collect();
        system.settle(&wanted)
    }

    fn remove(&self, subscriber: &Arc<Subscriber>) {
        self.subscribers
            .lock()
            .retain(|it| !Arc::ptr_eq(it, subscriber));
    }
}

/// The watches of files and folders that are shared: two subscribers of one folder have one watch of the
/// system, a file in a folder that is watched with all below it has none of its own, and the watch of
/// the system ends with the last subscriber that needs it.
///
/// A clone is the same set. The reports are told on one thread of the set, in the order they came.
#[derive(Clone)]
pub struct Watches(Arc<Shared>);

impl Watches {
    /// A set that watches nothing yet.
    ///
    /// # Errors
    ///
    /// Fails when the system does not let files be watched.
    pub fn new() -> io::Result<Self> {
        // Whether it can is known now, not with the first subscriber.
        recommended_watcher(|_| {}).map_err(io::Error::other)?;
        let (sender, reports) = unbounded();
        Ok(Self::over(sender, reports))
    }

    /// The set whose watchers send to `sender`, and which hears what comes by `reports`.
    fn over(
        sender: Sender<notify::Result<Event>>,
        reports: Receiver<notify::Result<Event>>,
    ) -> Self {
        let subscribers = Arc::new(Mutex::new(Vec::new()));
        let told = subscribers.clone();
        // It ends when all that hold the sender are gone: the system with its watchers.
        let teller = thread::spawn(move || {
            for report in reports {
                tell(report, &told);
            }
        });
        Self(Arc::new(Shared {
            system: Mutex::new(System {
                reports: sender,
                asked: Vec::new(),
            }),
            subscribers,
            teller: teller.thread().id(),
        }))
    }

    /// Calls `heard` with each change of `path`, a file or a folder, and of what is in it as deep as
    /// `depth` says, until the subscription is dropped. `heard` runs on the thread of the set and holds
    /// up the reports of all the others, so it only passes the report on.
    ///
    /// # Errors
    ///
    /// Fails when the path is not there, as [`io::ErrorKind::NotFound`], or the system watches no more
    /// of them.
    pub fn subscribe(
        &self,
        path: &Path,
        depth: Depth,
        heard: impl Fn(Report) + Send + 'static,
    ) -> io::Result<Subscription> {
        let subscriber = Arc::new(Subscriber {
            asked: path.to_path_buf(),
            path: crate::canonicalize(path)?,
            depth,
            heard: Mutex::new(Some(Box::new(heard))),
        });
        let shared = &self.0;
        let mut system = shared.system.lock();
        shared.subscribers.lock().push(subscriber.clone());
        let refused = shared.settle(&mut system);
        let own = refused
            .into_iter()
            .find_map(|(path, error)| (path == subscriber.path).then_some(error));
        if let Some(error) = own {
            shared.remove(&subscriber);
            return Err(io::Error::other(error));
        }
        drop(system);
        Ok(Subscription {
            shared: shared.clone(),
            subscriber,
        })
    }

    /// The paths that the system was asked for, in the order it was.
    #[cfg(test)]
    fn asked(&self) -> Vec<PathBuf> {
        let system = self.0.system.lock();
        system.asked.iter().map(|it| it.path.clone()).collect()
    }
}

impl fmt::Debug for Watches {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Watches").finish_non_exhaustive()
    }
}

/// Tells one report of the system to the subscribers it is for.
fn tell(report: notify::Result<Event>, subscribers: &Mutex<Vec<Arc<Subscriber>>>) {
    let event = match report {
        Ok(event) if event.need_rescan() => None,
        Ok(event) => Some(event),
        Err(error) => {
            // What the system could not report of one change says nothing of the next: the watch
            // goes on.
            tracing::warn!(
                "the watch of files reported an error for {:?}: {error:#}",
                error.paths
            );
            None
        }
    };
    // Not told under the lock: who hears can subscribe or unsubscribe.
    let told: Vec<_> = subscribers
        .lock()
        .iter()
        .filter_map(|subscriber| {
            let report = match &event {
                Some(event) if subscriber.wants(event) => {
                    Report::Changed(subscriber.as_asked(event))
                }
                Some(_) => return None,
                None => Report::Missed,
            };
            Some((subscriber.clone(), report))
        })
        .collect();
    for (subscriber, report) in told {
        if let Some(heard) = subscriber.heard.lock().as_ref() {
            heard(report);
        }
    }
}

/// One subscriber of [`Watches`], until it is dropped. After the drop it is told nothing more, and what
/// it was to be called with is dropped too. The drop waits for a report that is just being told.
#[must_use = "its drop ends the subscription"]
pub struct Subscription {
    shared: Arc<Shared>,
    subscriber: Arc<Subscriber>,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let shared = &self.shared;
        let mut system = shared.system.lock();
        shared.remove(&self.subscriber);
        // What the watch of a folder has covered needs its own now.
        for (path, error) in shared.settle(&mut system) {
            tracing::warn!(
                "{path:?} could not be watched again, its changes are not seen: {error:#}"
            );
        }
        drop(system);
        let heard = if thread::current().id() == shared.teller {
            // It can be dropped by what it is just telling, which then goes with the subscriber.
            self.subscriber
                .heard
                .try_lock()
                .and_then(|mut heard| heard.take())
        } else {
            self.subscriber.heard.lock().take()
        };
        drop(heard);
    }
}

impl fmt::Debug for Subscription {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Subscription")
            .field("path", &self.subscriber.asked)
            .field("depth", &self.subscriber.depth)
            .finish_non_exhaustive()
    }
}

/// Folders that are watched until this is dropped.
#[derive(Debug)]
pub struct Watch(
    #[expect(dead_code, reason = "their drop ends the watch")] Vec<Subscription>,
);

/// Calls `changed` with the paths that have changed in the folders, on a thread of the watch. No path
/// means that some changes were missed, so anything can be another. The paths have no links in them.
///
/// # Errors
///
/// Fails when a folder is not there or the system watches no more of them.
pub fn watch<'a>(
    folders: impl IntoIterator<Item = &'a Path>,
    depth: Depth,
    changed: impl Fn(Vec<PathBuf>) + Send + 'static,
) -> io::Result<Watch> {
    let watches = Watches::new()?;
    // One thread calls it, the lock only lets the subscriptions share it.
    let changed = Arc::new(Mutex::new(changed));
    let subscribe = |folder: &Path| {
        let changed = changed.clone();
        let folder = crate::canonicalize(folder)?;
        watches.subscribe(&folder, depth, move |report| {
            let paths = match report {
                Report::Changed(event) => event.paths,
                Report::Missed => Vec::new(),
            };
            (*changed.lock())(paths);
        })
    };
    let subscriptions = folders.into_iter().map(subscribe);
    Ok(Watch(subscriptions.collect::<io::Result<_>>()?))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use super::*;

    /// Far more than the system takes.
    const LIMIT: Duration = Duration::from_secs(20);

    #[test]
    fn a_change_is_told_as_deep_as_it_was_asked_for() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().canonicalize().unwrap();
        let inner = folder.join("inner");
        crate::create_dir(&inner).unwrap();
        let start = |depth| {
            let (sender, told) = mpsc::channel();
            let watch = watch([folder.as_path()], depth, move |paths| {
                sender.send(paths).unwrap();
            });
            (watch.unwrap(), told)
        };
        let waits = |told: &mpsc::Receiver<Vec<PathBuf>>, path: &Path| {
            let end = Instant::now() + LIMIT;
            while !told
                .recv_timeout(end - Instant::now())
                .unwrap()
                .contains(&path.to_path_buf())
            {}
        };
        let (_all, of_all) = start(Depth::All);
        let (_files, of_files) = start(Depth::Files);
        let (deep, near) = (inner.join("a"), folder.join("b"));
        crate::write(&deep, "1").unwrap();
        waits(&of_all, &deep);
        crate::write(&near, "1").unwrap();
        waits(&of_all, &near);
        waits(&of_files, &near);

        watch([folder.join("gone").as_path()], Depth::Files, |_| {}).unwrap_err();
    }

    /// What a subscriber of the number is told of, as (number, path).
    type Told = mpsc::Receiver<(usize, PathBuf)>;

    /// Subscribes as the subscriber `number`, whose paths go to `sender`.
    fn subscribe(
        watches: &Watches,
        path: &Path,
        depth: Depth,
        number: usize,
        sender: &mpsc::Sender<(usize, PathBuf)>,
    ) -> Subscription {
        let sender = sender.clone();
        let heard = move |report| {
            let Report::Changed(event) = report else {
                return;
            };
            for path in event.paths {
                #[expect(
                    clippy::let_underscore_must_use,
                    reason = "the watch goes on for a moment after the test has ended"
                )]
                let _ = sender.send((number, path));
            }
        };
        watches.subscribe(path, depth, heard).unwrap()
    }

    /// Whether the subscriber `number` is told of a write to `file`, which is waited for.
    fn is_told(told: &Told, number: usize, file: &Path) -> bool {
        crate::write(file, "another").unwrap();
        let end = Instant::now() + LIMIT;
        while let Ok(heard) = told.recv_timeout(end - Instant::now()) {
            if heard == (number, file.to_path_buf()) {
                return true;
            }
        }
        false
    }

    /// A folder for a test, without links in its path, and the folder `in` with `a.txt` in it.
    fn folder_with_file() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let held = tempfile::tempdir().unwrap();
        let inner = held.path().canonicalize().unwrap().join("in");
        crate::create_dir(&inner).unwrap();
        let file = inner.join("a.txt");
        crate::write(&file, "").unwrap();
        (held, inner, file)
    }

    #[test]
    fn an_event_is_named_as_the_subscriber_has_asked() {
        let subscriber = Subscriber {
            asked: "/link".into(),
            path: "/real/in".into(),
            depth: Depth::All,
            heard: Mutex::new(None),
        };
        let named = |path: &str| {
            let kind = EventKind::Modify(ModifyKind::Name(RenameMode::Both));
            let event = Event::new(kind).add_path(path.into());
            let event = subscriber.as_asked(&event.add_path("/real/other".into()));
            assert_eq!(event.kind, kind);
            // As texts: a path is equal to the same one with a separator at its end.
            event
                .paths
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(named("/real/in"), ["/link", "/real/other"]);
        assert_eq!(named("/real/in/b/c.txt"), ["/link/b/c.txt", "/real/other"]);
        // Only its name begins the same.
        assert_eq!(named("/real/inner"), ["/real/inner", "/real/other"]);
    }

    #[test]
    fn each_subscriber_hears_of_a_file_under_its_own_name() {
        let (_held, folder, file) = folder_with_file();
        let link = folder.with_file_name("link");
        crate::symlink(&folder, &link).unwrap();
        let linked = link.join("a.txt");
        let (sender, told) = mpsc::channel();
        let watches = Watches::new().unwrap();
        let _subscriptions = [
            subscribe(&watches, &linked, Depth::Files, 1, &sender),
            subscribe(&watches, &file, Depth::Files, 2, &sender),
            subscribe(&watches, &link, Depth::All, 3, &sender),
        ];

        crate::write(&file, "another").unwrap();
        let mut awaited = vec![(1, linked.clone()), (2, file), (3, linked)];
        let end = Instant::now() + LIMIT;
        while !awaited.is_empty() {
            let Ok(heard) = told.recv_timeout(end - Instant::now()) else {
                panic!("nobody was told of {awaited:?}");
            };
            awaited.retain(|it| *it != heard);
        }
    }

    #[test]
    fn a_file_in_a_watched_folder_needs_no_watch_of_its_own() {
        let (held, folder_in, inside) = folder_with_file();
        let outside = held.path().canonicalize().unwrap().join("b.txt");
        crate::write(&outside, "").unwrap();
        let (sender, told) = mpsc::channel();
        let watches = Watches::new().unwrap();

        let of_folder = subscribe(&watches, &folder_in, Depth::All, 1, &sender);
        let of_inside = subscribe(&watches, &inside, Depth::Files, 2, &sender);
        assert_eq!(watches.asked(), std::slice::from_ref(&folder_in));
        assert!(is_told(&told, 2, &inside));
        let of_outside = subscribe(&watches, &outside, Depth::Files, 2, &sender);
        assert_eq!(watches.asked(), [folder_in, outside.clone()]);
        assert!(is_told(&told, 2, &outside));

        // Without the folder the file is watched on its own.
        drop(of_folder);
        assert_eq!(watches.asked(), [outside, inside.clone()]);
        assert!(is_told(&told, 2, &inside));
        drop(of_inside);
        drop(of_outside);
        assert_eq!(watches.asked(), [] as [PathBuf; 0]);
    }

    /// What the system could not report of one change does not end the reports of the next.
    #[test]
    fn a_report_of_an_error_does_not_end_the_watch() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.txt");
        crate::write(&file, "alpha").unwrap();
        let real = file.canonicalize().unwrap();

        // In place of the system's own reports.
        let (reports, taken) = unbounded();
        let watches = Watches::over(reports.clone(), taken);
        let (sender, told) = mpsc::channel();
        let (missed, is_missed) = mpsc::channel();
        let _held = subscribe(&watches, &file, Depth::Files, 7, &sender);
        let _other = watches
            .subscribe(folder.path(), Depth::Files, move |report| {
                if matches!(report, Report::Missed) {
                    missed.send(()).unwrap();
                }
            })
            .unwrap();

        let error = notify::Error::generic("the queue ran over");
        reports.send(Err(error)).unwrap();
        let kind = EventKind::Modify(ModifyKind::Any);
        reports.send(Ok(Event::new(kind).add_path(real))).unwrap();
        assert_eq!(told.recv_timeout(LIMIT).ok(), Some((7, file)));
        // Who cannot do without a change hears that some were missed.
        assert_eq!(is_missed.recv_timeout(LIMIT), Ok(()));
    }

    #[test]
    fn two_subscribers_of_a_folder_share_one_watch_that_ends_with_the_last() {
        let (_held, folder, file) = folder_with_file();
        let (sender, told) = mpsc::channel();
        let watches = Watches::new().unwrap();
        // A clone is the same set.
        let same = watches.clone();
        let first = subscribe(&watches, &folder, Depth::All, 1, &sender);
        let second = subscribe(&same, &folder, Depth::All, 2, &sender);
        assert_eq!(watches.asked(), std::slice::from_ref(&folder));

        // Each of them is told of the change.
        crate::write(&file, "another").unwrap();
        let mut waited_for = vec![(1, file.clone()), (2, file.clone())];
        while !waited_for.is_empty() {
            let heard = told
                .recv_timeout(LIMIT)
                .unwrap_or_else(|_| panic!("no report of {waited_for:?}"));
            waited_for.retain(|waited| *waited != heard);
        }

        drop(first);
        assert_eq!(watches.asked(), std::slice::from_ref(&folder));
        assert!(is_told(&told, 2, &file));
        drop(second);
        assert_eq!(watches.asked(), [] as [PathBuf; 0]);
    }

    #[test]
    fn a_dropped_subscriber_is_told_nothing_and_holds_nothing() {
        let (_held, folder, file) = folder_with_file();
        let (sender, told) = mpsc::channel();
        let watches = Watches::new().unwrap();
        let stays = subscribe(&watches, &folder, Depth::All, 1, &sender);

        // How many times the other one was called. Only what it is called with holds it too.
        let calls = Arc::new(AtomicUsize::new(0));
        let counts = calls.clone();
        let gone = watches
            .subscribe(&folder, Depth::All, move |_| {
                counts.fetch_add(1, Ordering::SeqCst);
            })
            .unwrap();
        assert!(is_told(&told, 1, &file));
        // The reports of one change come to it too, before or after the other one.
        let end = Instant::now() + LIMIT;
        while calls.load(Ordering::SeqCst) == 0 {
            assert!(
                Instant::now() < end,
                "the second subscriber is told nothing"
            );
            thread::sleep(Duration::from_millis(10));
        }

        drop(gone);
        assert_eq!(Arc::strong_count(&calls), 1);
        let before = calls.load(Ordering::SeqCst);
        // The one that stays hears of the next change after the dropped one would have.
        assert!(is_told(&told, 1, &file));
        assert_eq!(calls.load(Ordering::SeqCst), before);
        assert_eq!(watches.asked(), std::slice::from_ref(&folder));
        drop(stays);
    }

    #[test]
    fn a_subscriber_can_unsubscribe_by_what_it_hears() {
        let (_held, folder, file) = folder_with_file();
        let watches = Watches::new().unwrap();
        let own = Arc::new(Mutex::new(None::<Subscription>));
        let (done, is_done) = mpsc::channel();
        let dropped = own.clone();
        let subscription = watches.subscribe(&folder, Depth::All, move |_| {
            // The system can tell of how the folder was made before the subscription is there.
            let subscription = dropped.lock().take();
            if subscription.is_some() {
                drop(subscription);
                done.send(()).unwrap();
            }
        });
        *own.lock() = Some(subscription.unwrap());
        crate::write(&file, "another").unwrap();
        assert_eq!(is_done.recv_timeout(LIMIT), Ok(()));
        assert_eq!(watches.asked(), [] as [PathBuf; 0]);
    }

    #[test]
    fn no_change_is_lost_while_other_watches_come_and_go() {
        let (held, folder, _file) = folder_with_file();
        let (sender, told) = mpsc::channel();
        let watches = Watches::new().unwrap();
        let _held = subscribe(&watches, &folder, Depth::All, 1, &sender);
        // Elsewhere, so that each of them needs a watch of the system.
        let others: Vec<_> = (0..10)
            .map(|number| held.path().join(format!("other-{number}")))
            .collect();
        for other in &others {
            crate::create_dir(other).unwrap();
        }
        let made: Vec<_> = (0..100)
            .map(|number| folder.join(format!("{number}.txt")))
            .collect();
        thread::scope(|scope| {
            scope.spawn(|| {
                for other in &others {
                    drop(subscribe(&watches, other, Depth::All, 2, &sender));
                }
            });
            for path in &made {
                crate::write(path, "").unwrap();
                thread::sleep(Duration::from_millis(10));
            }
        });
        let mut left: Vec<_> = made.iter().collect();
        while !left.is_empty() {
            let (_, path) = told
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|_| panic!("{} were never told", left.len()));
            left.retain(|it| **it != path);
        }
    }

    /// The system tells a watch of a folder alone nothing of what is deeper.
    #[test]
    fn a_deeper_subscriber_of_a_watched_folder_is_told_of_what_is_deep() {
        let (held, _inner, deep) = folder_with_file();
        let folder = held.path().canonicalize().unwrap();
        let (sender, told) = mpsc::channel();
        let watches = Watches::new().unwrap();
        let _near = subscribe(&watches, &folder, Depth::Files, 1, &sender);
        let all = subscribe(&watches, &folder, Depth::All, 2, &sender);
        assert_eq!(watches.asked(), std::slice::from_ref(&folder));
        assert!(is_told(&told, 2, &deep));

        // The one that is left is told only of what is right in the folder.
        drop(all);
        let near = folder.join("b.txt");
        crate::write(&deep, "once more").unwrap();
        crate::write(&near, "").unwrap();
        loop {
            let heard = told.recv_timeout(LIMIT).unwrap();
            assert_ne!(heard, (1, deep.clone()));
            if heard == (1, near.clone()) {
                break;
            }
        }
    }
}
