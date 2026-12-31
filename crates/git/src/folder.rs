//! The state of git in one folder that somebody uses, and the turns of those who change a repository.

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use events::Sender;
use fs::Watches;
use parking_lot::{Condvar, Mutex};

use crate::read::{self, State};
use crate::{Changed, Error, Scope, Watch};

/// A folder with its watch. The state is read when somebody asks for it for the first time, and then only
/// after a report of the watch.
pub(crate) struct Folder {
    cwd: PathBuf,
    watches: Watches,
    events: Sender<Changed>,
    /// `None` until the first question, and when the folder cannot be watched.
    watch: Mutex<Option<Watch>>,
    look: Mutex<Look>,
    looked: Condvar,
}

/// One look goes at a time. Who asks while one runs needs the next one, as the running one can have read
/// already what has changed since, and all who wait share that next one.
#[derive(Default)]
struct Look {
    begun: u64,
    ended: u64,
    /// As the last look that could read it has found it.
    known: Option<Arc<State>>,
    /// Why the last look could not.
    error: Option<Error>,
}

/// Its drop, after a panic too, lets the others go on.
struct Running<'a>(&'a Folder);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut look = self.0.look.lock();
        look.ended = look.begun;
        self.0.looked.notify_all();
    }
}

impl Folder {
    pub fn new(cwd: &Path, watches: Watches, events: Sender<Changed>) -> Self {
        Self {
            cwd: cwd.to_path_buf(),
            watches,
            events,
            watch: Mutex::default(),
            look: Mutex::default(),
            looked: Condvar::new(),
        }
    }

    /// The state as it was read last. The first time it is read, and always when it could not be, or when
    /// no watch would tell that it is another.
    pub fn known(self: &Arc<Self>) -> Result<Arc<State>, Error> {
        if self.is_watched() {
            let look = self.look.lock();
            if let (Some(known), None) = (&look.known, &look.error) {
                return Ok(known.clone());
            }
        }
        self.look()
    }

    /// Begins the watch when there is none yet.
    fn is_watched(self: &Arc<Self>) -> bool {
        let mut watch = self.watch.lock();
        if watch.is_some() {
            return true;
        }
        // The watch must not hold what holds it.
        let folder = Arc::downgrade(self);
        let changed = move || {
            if let Some(folder) = folder.upgrade() {
                folder.changed();
            }
        };
        let started =
            Watch::start(&self.watches, &self.cwd, Scope::Repository, changed);
        match started {
            Ok(started) => {
                *watch = Some(started);
                // Nobody has told of what came before.
                self.look.lock().known = None;
                true
            }
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            Err(error) => {
                tracing::warn!(
                    "{:?} could not be watched, its changes are not seen: {error:#}",
                    self.cwd
                );
                false
            }
        }
    }

    /// Hears of a file too that is in the repository and not in the folder.
    pub fn follow(self: &Arc<Self>, path: &Path) {
        if self.is_watched()
            && let Some(watch) = &*self.watch.lock()
        {
            watch.follow(path);
        }
    }

    /// Something was changed: reads the state again and tells of it.
    pub fn changed(&self) {
        match self.look() {
            Ok(_) => {}
            Err(error @ Error::NoFolder(_)) => tracing::debug!("{error}"),
            Err(error) => {
                let causes = std::error::Error::source(&error);
                tracing::warn!(
                    "{error}: {}",
                    causes.map_or_else(String::new, ToString::to_string)
                );
            }
        }
        // The text of a file can be another where the state is the same.
        self.events.send(&Changed::Patches(self.cwd.clone()));
    }

    /// Waits for a look that begins after this call.
    fn look(&self) -> Result<Arc<State>, Error> {
        let mut look = self.look.lock();
        let wanted = look.begun + 1;
        while look.ended < wanted {
            if look.begun > look.ended {
                self.looked.wait(&mut look);
                continue;
            }
            look.begun += 1;
            drop(look);
            let running = Running(self);
            self.take(read::state(&self.cwd));
            drop(running);
            look = self.look.lock();
        }
        match (&look.error, &look.known) {
            (Some(error), _) => Err(error.clone()),
            (None, Some(known)) => Ok(known.clone()),
            (None, None) => Err(Error::failed(
                format!("The changes in {} are not known", self.cwd.display()),
                io::Error::other("the last look at them has not ended well"),
            )),
        }
    }

    fn take(&self, read: Result<State, Error>) {
        let mut look = self.look.lock();
        match read {
            Ok(state) => {
                let had_error = look.error.take().is_some();
                let is_same = look.known.as_deref() == Some(&state);
                let is_first = look.known.replace(Arc::new(state)).is_none();
                // Who has asked for the first one has it as the answer.
                if had_error || (!is_first && !is_same) {
                    self.events.send(&Changed::Status(self.cwd.clone()));
                }
            }
            Err(error) => look.error = Some(error),
        }
    }
}

/// Those who change one repository, one after another in the order they came: git would refuse the second
/// of two at once. Who reads does not wait here.
#[derive(Default)]
pub(crate) struct Queue {
    turns: Mutex<Turns>,
    ended: Condvar,
}

#[derive(Default)]
struct Turns {
    given: u64,
    ended: u64,
}

/// The next one comes after its drop.
pub(crate) struct Turn<'a>(&'a Queue);

impl Queue {
    /// Waits for its turn.
    pub fn turn(&self) -> Turn<'_> {
        let mut turns = self.turns.lock();
        let own = turns.given;
        turns.given += 1;
        while turns.ended != own {
            self.ended.wait(&mut turns);
        }
        Turn(self)
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.0.turns.lock().ended += 1;
        self.0.ended.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::support::repository;

    /// Far more than it takes on a busy computer.
    const LIMIT: Duration = Duration::from_secs(20);

    fn until(what: &str, is_so: impl Fn() -> bool) {
        let started = Instant::now();
        while !is_so() {
            assert!(started.elapsed() < LIMIT, "it never came: {what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn all_who_ask_while_a_look_runs_share_the_next_one() {
        let (held, _repo) = repository(&["a.txt"]);
        let folder =
            Folder::new(held.path(), Watches::new().unwrap(), Sender::default());
        folder.look.lock().begun = 1;
        // As if another thread was reading it.
        let running = Running(&folder);
        thread::scope(|scope| {
            let asking: Vec<_> =
                (0..20).map(|_| scope.spawn(|| folder.look())).collect();
            thread::sleep(Duration::from_millis(100));
            assert!(asking.iter().all(|it| !it.is_finished()));
            drop(running);
            for asked in asking {
                asked.join().unwrap().unwrap();
            }
        });
        // One more can have begun when a thread came late.
        assert!(folder.look.lock().begun <= 3);
    }

    #[test]
    fn a_look_that_has_panicked_does_not_hold_the_others() {
        let (held, _repo) = repository(&["a.txt"]);
        let folder =
            Folder::new(held.path(), Watches::new().unwrap(), Sender::default());
        folder.look.lock().begun = 1;
        drop(Running(&folder));
        folder.look().unwrap();
    }

    #[test]
    fn changes_go_one_by_one_in_their_order() {
        let queue = Queue::default();
        let done = Mutex::new(Vec::new());
        thread::scope(|scope| {
            let first = queue.turn();
            for number in 0..10 {
                let (queue, done) = (&queue, &done);
                scope.spawn(move || {
                    let _turn = queue.turn();
                    done.lock().push(number);
                });
                until("its place", || queue.turns.lock().given == number + 2);
            }
            assert!(done.lock().is_empty());
            drop(first);
        });
        assert_eq!(*done.lock(), (0..10).collect::<Vec<_>>());
    }
}
