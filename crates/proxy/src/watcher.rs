use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use crossbeam_channel::{Receiver, unbounded};
use notify::{
    Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher,
    event::{ModifyKind, RenameMode},
    recommended_watcher,
};
use parking_lot::Mutex;

/// Wrapper around a `notify::Watcher`. It runs the inner watcher
/// in a separate thread, and communicates with it via a [crossbeam channel].
/// [crossbeam channel]: <https://docs.rs/crossbeam-channel>
pub struct FileWatcher {
    rx_event: Option<Receiver<Result<Event, notify::Error>>>,
    inner: RecommendedWatcher,
    state: Arc<Mutex<WatcherState>>,
}

#[derive(Debug, Default)]
struct WatcherState {
    watchees: Vec<Watchee>,
    /// The paths that the system was asked for. On macOS each change of them stops the reports of
    /// all the others for a tenth of a second, so what lies in a watched folder has no own one.
    asked_system: Vec<PathBuf>,
}

impl WatcherState {
    /// Whether the reports of `path` come by the watch of the system for it or for a folder above.
    fn is_covered(&self, path: &Path) -> bool {
        self.asked_system.iter().any(|asked| {
            asked == path
                || path.starts_with(asked)
                    && self
                        .watchees
                        .iter()
                        .any(|it| it.recursive && it.path == *asked)
        })
    }
}

/// Tracks a registered 'that-which-is-watched'.
#[doc(hidden)]
struct Watchee {
    /// The path as `watch` was given it, which can go through a link.
    asked: PathBuf,
    /// The canonical path, under which the reports come.
    path: PathBuf,
    recursive: bool,
    token: WatchToken,
    filter: Option<Box<PathFilter>>,
}

/// Token provided to `FileWatcher`, to associate events with
/// interested parties.
///
/// Note: `WatchToken`s are assumed to correspond with an
/// 'area of interest'; that is, they are used to route delivery
/// of events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchToken(pub usize);

/// A trait for types which can be notified of new events.
/// New events are accessible through the `FileWatcher` instance.
pub trait Notify: Send {
    fn notify(&self, events: Vec<(WatchToken, Event)>);
}

pub(crate) type PathFilter = dyn Fn(&Path) -> bool + Send + 'static;

impl FileWatcher {
    /// Watches nothing yet.
    ///
    /// # Panics
    ///
    /// Panics when the system does not let files be watched.
    #[must_use]
    pub fn new() -> Self {
        let (tx_event, rx_event) = unbounded();

        let state = Arc::new(Mutex::new(WatcherState::default()));

        let inner = recommended_watcher(tx_event).expect("watcher should spawn");

        FileWatcher {
            rx_event: Some(rx_event),
            inner,
            state,
        }
    }

    /// Tells `peer` of each change from now on, on a thread of its own.
    ///
    /// # Panics
    ///
    /// Panics when it is called a second time.
    pub fn notify<T: Notify + 'static>(&mut self, peer: T) {
        let rx_event = self.rx_event.take().expect("a watcher is listened to once");
        let state = self.state.clone();
        std::thread::spawn(move || {
            // The loop ends when the watcher, which holds the sender, is dropped.
            for event in rx_event {
                let event = match event {
                    Ok(event) => event,
                    Err(err) => {
                        // What the system could not report of one change says nothing
                        // of the next: the watch goes on.
                        tracing::warn!(
                            "the file watcher reported an error for {:?}: {err:#}",
                            err.paths
                        );
                        continue;
                    }
                };
                let mut events = Vec::new();
                {
                    let mut state = state.lock();
                    let WatcherState {
                        ref mut watchees, ..
                    } = *state;

                    watchees
                        .iter()
                        .filter(|w| w.wants_event(&event))
                        .for_each(|w| events.push((w.token, w.as_asked(&event))));
                }

                peer.notify(events);
            }
        });
    }

    /// Begin watching `path`, whose events name it as given here. As `Event`s (documented in the
    /// [notify](https://docs.rs/notify) crate) arrive, they are stored
    /// with the associated `token` and a task is added to the runloop's
    /// idle queue.
    ///
    /// Delivery of events then requires that the runloop's handler
    /// correctly forward the `handle_idle` call to the interested party.
    pub fn watch(&mut self, path: &Path, recursive: bool, token: WatchToken) {
        self.watch_impl(path, recursive, token, None);
    }

    fn watch_impl(
        &mut self,
        path: &Path,
        recursive: bool,
        token: WatchToken,
        filter: Option<Box<PathFilter>>,
    ) {
        let asked = path.to_owned();
        let path = match path.canonicalize() {
            Ok(ref p) => p.to_owned(),
            // A file that is not there yet, as a new one before it is saved.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                tracing::debug!("{asked:?} is not watched, it is not there: {err}");
                return;
            }
            Err(err) => {
                tracing::warn!(
                    "{asked:?} is not watched, its path could not be resolved: \
                     {err:#}"
                );
                return;
            }
        };

        let mut state = self.state.lock();

        let w = Watchee {
            asked,
            path,
            recursive,
            token,
            filter,
        };
        if !state.is_covered(&w.path) {
            match self.inner.watch(&w.path, mode_from_bool(w.recursive)) {
                Ok(()) => state.asked_system.push(w.path.clone()),
                Err(err) => tracing::warn!(
                    "{:?} could not be watched, its changes are not seen: {err:#}",
                    w.path
                ),
            }
        }
        state.watchees.push(w);
    }

    /// Removes the provided token/path pair from the watch list, by the path `watch` was given.
    /// Does not stop watching this path, if it is associated with
    /// other tokens.
    pub(crate) fn unwatch(&mut self, path: &Path, token: WatchToken) {
        let mut state = self.state.lock();

        let idx = state
            .watchees
            .iter()
            .position(|w| w.token == token && w.asked == path);

        if let Some(idx) = idx {
            let removed = state.watchees.remove(idx);
            let asked = state.asked_system.iter().position(|it| *it == removed.path);
            let Some(asked) = asked else {
                return;
            };
            if state.watchees.iter().any(|w| w.path == removed.path) {
                return;
            }
            state.asked_system.remove(asked);
            if let Err(err) = self.inner.unwatch(&removed.path) {
                // A path that was deleted is no longer watched: there is nothing to
                // take back.
                // Linux takes the watch of a deleted file back itself, and then says
                // the watch is not valid.
                let gone = match &err.kind {
                    notify::ErrorKind::WatchNotFound => true,
                    notify::ErrorKind::Io(io) => {
                        io.kind() == std::io::ErrorKind::InvalidInput
                    }
                    _ => false,
                };
                if gone {
                    tracing::debug!(
                        "{:?} is gone and no longer watched: {err:?}",
                        removed.path
                    );
                } else {
                    tracing::error!(
                        "the watch of {:?} could not be taken back: {err:?}",
                        removed.path
                    );
                }
            }
            // What the watch of the folder has covered needs its own now.
            if removed.recursive {
                let uncovered: Vec<_> = state
                    .watchees
                    .iter()
                    .filter(|w| w.path.starts_with(&removed.path))
                    .map(|w| (w.path.clone(), mode_from_bool(w.recursive)))
                    .collect();
                for (path, mode) in uncovered {
                    if state.is_covered(&path) {
                        continue;
                    }
                    match self.inner.watch(&path, mode) {
                        Ok(()) => state.asked_system.push(path),
                        Err(err) => tracing::warn!(
                            "{path:?} could not be watched again, its changes \
                             are not seen: {err:#}"
                        ),
                    }
                }
            }
        }
    }
}

impl Default for FileWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Watchee {
    fn wants_event(&self, event: &Event) -> bool {
        match &event.kind {
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
                if event.paths.len() == 2 {
                    //There will be two paths. First is "from" and other is "to".
                    self.applies_to_path(&event.paths[0])
                        || self.applies_to_path(&event.paths[1])
                } else {
                    false
                }
            }
            EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(_)
                if event.paths.len() == 1 =>
            {
                self.applies_to_path(&event.paths[0])
            }
            _ => false,
        }
    }

    /// The event with every path under this one named as it was asked for.
    fn as_asked(&self, event: &Event) -> Event {
        let mut event = event.clone();
        for path in &mut event.paths {
            match path.strip_prefix(&self.path) {
                // A join with nothing would end the path in a separator.
                Ok(rest) if rest.as_os_str().is_empty() => {
                    path.clone_from(&self.asked);
                }
                Ok(rest) => *path = self.asked.join(rest),
                // A path outside this one, as the other end of a rename, stays as it is.
                Err(_) => {}
            }
        }
        event
    }

    fn applies_to_path(&self, path: &Path) -> bool {
        let general_case = if path.starts_with(&self.path) {
            (self.recursive || self.path == path)
                || path.parent() == Some(self.path.as_path())
        } else {
            false
        };

        if let Some(ref filter) = self.filter {
            general_case && filter(path)
        } else {
            general_case
        }
    }
}
impl std::fmt::Debug for Watchee {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(
            f,
            "Watchee path: {:?}, r {}, t {} f {}",
            self.path,
            self.recursive,
            self.token.0,
            self.filter.is_some()
        )
    }
}

fn mode_from_bool(is_recursive: bool) -> RecursiveMode {
    if is_recursive {
        RecursiveMode::Recursive
    } else {
        RecursiveMode::NonRecursive
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        path::{Path, PathBuf},
        time::Duration,
    };

    use crossbeam_channel::{Receiver, Sender, unbounded};
    use notify::Event;

    use super::{FileWatcher, Notify, WatchToken};

    struct Paths(Sender<(usize, PathBuf)>);

    impl Notify for Paths {
        fn notify(&self, events: Vec<(WatchToken, Event)>) {
            for (token, event) in events {
                for path in event.paths {
                    #[expect(
                        clippy::let_underscore_must_use,
                        reason = "the watcher goes on for a moment after the test has ended"
                    )]
                    let _ = self.0.send((token.0, path));
                }
            }
        }
    }

    #[test]
    fn a_report_names_the_path_each_watch_asked_for() {
        let folder = tempfile::tempdir().unwrap();
        let real = folder.path().join("real");
        let linked = folder.path().join("linked");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("a.txt"), "alpha").unwrap();
        std::os::unix::fs::symlink(&real, &linked).unwrap();

        let (sender, receiver) = unbounded();
        let mut watcher = FileWatcher::new();
        watcher.notify(Paths(sender));
        watcher.watch(&linked, true, WatchToken(1));
        watcher.watch(&real.join("a.txt"), false, WatchToken(2));
        watcher.watch(&linked.join("a.txt"), false, WatchToken(3));
        std::fs::write(real.join("a.txt"), "beta").unwrap();

        let mut waited_for = vec![
            (1, linked.join("a.txt")),
            (2, real.join("a.txt")),
            (3, linked.join("a.txt")),
        ];
        while !waited_for.is_empty() {
            let (token, path) = receiver
                .recv_timeout(Duration::from_secs(20))
                .unwrap_or_else(|_| panic!("no report of {waited_for:?}"));
            waited_for.retain(|waited| *waited != (token, path.clone()));
        }
    }

    /// The next report of a write to `file`, if one comes.
    fn is_reported(receiver: &Receiver<(usize, PathBuf)>, file: &Path) -> bool {
        std::fs::write(file, "another")
            .expect("the file of the test can be written");
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while let Ok((token, path)) = receiver.recv_deadline(end) {
            if (token, path.as_path()) == (2, file) {
                return true;
            }
        }
        false
    }

    #[test]
    fn a_file_in_a_watched_folder_needs_no_watch_of_its_own() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let (inside, outside) = (root.join("in/a.txt"), root.join("b.txt"));
        let folder_in = root.join("in");
        std::fs::create_dir(&folder_in).unwrap();
        for file in [&inside, &outside] {
            std::fs::write(file, "").unwrap();
        }
        let (sender, receiver) = unbounded();
        let mut watcher = FileWatcher::new();
        watcher.notify(Paths(sender));
        let asked =
            |watcher: &FileWatcher| watcher.state.lock().asked_system.clone();

        watcher.watch(&folder_in, true, WatchToken(1));
        watcher.watch(&inside, false, WatchToken(2));
        assert_eq!(asked(&watcher), std::slice::from_ref(&folder_in));
        assert!(is_reported(&receiver, &inside));
        watcher.watch(&outside, false, WatchToken(2));
        assert_eq!(asked(&watcher), [folder_in.clone(), outside.clone()]);
        assert!(is_reported(&receiver, &outside));

        // Without the folder the file is watched on its own.
        watcher.unwatch(&folder_in, WatchToken(1));
        assert_eq!(asked(&watcher), [outside.clone(), inside.clone()]);
        assert!(is_reported(&receiver, &inside));
        watcher.unwatch(&inside, WatchToken(2));
        watcher.unwatch(&outside, WatchToken(2));
        assert_eq!(asked(&watcher), [] as [std::path::PathBuf; 0]);
    }

    /// What the system could not report of one change does not end the reports of the next.
    #[test]
    fn a_report_of_an_error_does_not_end_the_watch() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.txt");
        std::fs::write(&file, "alpha").unwrap();
        let real = file.canonicalize().unwrap();

        let (sender, receiver) = unbounded();
        let (reports, taken) = unbounded();
        let mut watcher = FileWatcher::new();
        // In place of the system's own reports.
        watcher.rx_event = Some(taken);
        watcher.notify(Paths(sender));
        watcher.watch(&file, false, WatchToken(7));

        let error = notify::Error::generic("the queue ran over");
        reports.send(Err(error)).unwrap();
        let kind = notify::EventKind::Modify(notify::event::ModifyKind::Any);
        reports.send(Ok(Event::new(kind).add_path(real))).unwrap();
        let reported = receiver.recv_timeout(Duration::from_secs(20));
        assert_eq!(reported.ok(), Some((7, file)));
    }
}
