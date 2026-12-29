//! The proxies of folders: each starts with the first use of its folder and ends some time after nobody
//! needs it. It watches the files of the folder and has its language servers, which take gigabytes.

use std::collections::{HashMap, HashSet};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use parking_lot::Mutex;

use crate::handle::Handle;
use crate::keeper;

/// How long the proxy of a folder stays after the window has left it. The user often comes back, and a
/// language server takes minutes to know a large project again.
pub(crate) const IDLE: Duration = Duration::from_secs(10 * 60);

pub(crate) struct Roots {
    shared: Arc<Shared>,
    /// Wakes the thread that ends them.
    keeper: Sender<()>,
}

struct Shared {
    /// By the folder, a main one or a worktree.
    proxies: Mutex<HashMap<PathBuf, Arc<Handle>>>,
    /// The folders that the window works over.
    shown: Mutex<HashSet<PathBuf>>,
    /// Since when nobody needs them.
    quiet: Mutex<HashMap<PathBuf, Instant>>,
    idle: Duration,
}

/// As the map of the proxies.
impl Deref for Roots {
    type Target = Mutex<HashMap<PathBuf, Arc<Handle>>>;

    fn deref(&self) -> &Self::Target {
        &self.shared.proxies
    }
}

impl Roots {
    pub fn new(idle: Duration) -> Self {
        let (keeper, woken) = crossbeam_channel::unbounded();
        let shared = Arc::new(Shared {
            proxies: Mutex::default(),
            shown: Mutex::default(),
            quiet: Mutex::default(),
            idle,
        });
        let tidied = Arc::downgrade(&shared);
        let tidy = move || tidied.upgrade()?.tidy();
        if let Err(error) = keeper::start("idle folders", woken, tidy) {
            tracing::error!(%error, "the proxies of folders will not end by themselves");
        }
        Self { shared, keeper }
    }

    /// The window works over these folders now.
    pub fn show(&self, folders: &[PathBuf]) {
        *self.shared.shown.lock() = folders.iter().cloned().collect();
        self.wake();
    }

    pub fn is_shown(&self, folder: &Path) -> bool {
        self.shared.shown.lock().contains(folder)
    }

    /// A proxy has started, for a folder that need not be shown.
    pub(crate) fn wake(&self) {
        if self.keeper.send(()).is_err() {
            tracing::debug!("nobody ends the proxies of idle folders");
        }
    }
}

impl Shared {
    /// Ends the proxies that nobody has needed for long enough. Returns when to look again.
    fn tidy(&self) -> Option<Instant> {
        let (now, mut next) = (Instant::now(), None);
        let mut ended = Vec::new();
        {
            let mut proxies = self.proxies.lock();
            let (shown, mut quiet) = (self.shown.lock(), self.quiet.lock());
            quiet.retain(|cwd, _| proxies.contains_key(cwd));
            proxies.retain(|cwd, proxy| {
                if shown.contains(cwd) {
                    quiet.remove(cwd);
                    return true;
                }
                // A call that runs holds it too.
                let is_used = proxy.is_used() || Arc::strong_count(proxy) > 1;
                if is_used {
                    // Nobody says when a document or a terminal is closed, so it is looked at again.
                    quiet.remove(cwd);
                }
                let since = match is_used {
                    true => now,
                    false => *quiet.entry(cwd.clone()).or_insert(now),
                };
                let end = since + self.idle;
                if end <= now {
                    ended.push(proxy.clone());
                    return false;
                }
                next = Some(next.map_or(end, |next: Instant| next.min(end)));
                true
            });
        }
        for proxy in ended {
            let cwd = proxy.cwd().display();
            tracing::debug!(%cwd, "the proxy of an idle folder ends");
        }
        next
    }
}
