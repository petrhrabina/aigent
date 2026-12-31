//! The proxies of folders: each starts with the first use of its folder and ends some time after nobody
//! needs it. It watches the files of the folder and has its language servers, which take gigabytes.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use parking_lot::{Mutex, RwLock};

use crate::messages::Listeners;
use crate::{Error, Line, Listener, Root, Serves};

/// How long the proxy of a folder stays after the window has left it. The user often comes back, and a
/// language server takes minutes to know a large project again.
pub const IDLE: Duration = Duration::from_mins(10);

/// How long an answer of a proxy may take. A large repository on a slow disk fits into it.
const LIMIT: Duration = Duration::from_secs(30);

/// Makes a listener for each proxy that starts.
type Hears = Box<dyn Fn(&Path, &Line) -> Box<dyn Listener> + Send + Sync>;

/// The proxies of all folders. A copy has the same ones.
#[derive(Clone)]
pub struct Roots {
    shared: Arc<Shared>,
    /// Wakes the thread that ends them.
    keeper: Sender<()>,
}

struct Shared {
    /// By the folder, a main one or a worktree.
    proxies: Mutex<HashMap<PathBuf, Arc<Root>>>,
    /// The folders that the window works over.
    shown: Mutex<HashSet<PathBuf>>,
    /// Since when nobody needs them.
    quiet: Mutex<HashMap<PathBuf, Instant>>,
    listeners: RwLock<Vec<Hears>>,
    idle: Duration,
    serves: Arc<dyn Serves>,
}

impl Roots {
    /// The proxy of a folder ends `idle` after nobody has needed it, see [`IDLE`]. `serves` is
    /// what the proxies do.
    #[must_use]
    pub fn new(idle: Duration, serves: Arc<dyn Serves>) -> Self {
        let (keeper, woken) = crossbeam_channel::unbounded();
        let shared = Arc::new(Shared {
            proxies: Mutex::default(),
            shown: Mutex::default(),
            quiet: Mutex::default(),
            listeners: RwLock::default(),
            idle,
            serves,
        });
        let tidied = Arc::downgrade(&shared);
        let tidy = move || tidied.upgrade()?.tidy();
        if let Err(error) = keeper::start("idle folders", woken, tidy) {
            tracing::error!(%error, "the proxies of folders will not end by themselves");
        }
        Self { shared, keeper }
    }

    /// Has each proxy that starts from now on listened to. `listener` is called before the first
    /// question to it, and must not call back here.
    pub fn listen<L: Listener + 'static>(
        &self,
        listener: impl Fn(&Path, &Line) -> L + Send + Sync + 'static,
    ) {
        let listener: Hears =
            Box::new(move |cwd, line| Box::new(listener(cwd, line)));
        self.shared.listeners.write().push(listener);
    }

    /// The proxy of the folder when it runs. Another one is not started.
    #[must_use]
    pub fn running(&self, cwd: &Path) -> Option<Arc<Root>> {
        self.shared.proxies.lock().get(cwd).cloned()
    }

    /// The proxy of the folder, started when there is none.
    ///
    /// # Errors
    ///
    /// [`Error::Folder`] when the folder cannot be read, [`Error::NotStarted`] when the system gives no
    /// thread.
    pub fn root(&self, cwd: &Path) -> Result<Arc<Root>, Error> {
        if let Some(running) = self.running(cwd) {
            return Ok(running);
        }
        // A folder that is gone gets no threads. The look at a slow disk holds up no other folder.
        fs::read_dir(cwd).map_err(|error| Error::Folder {
            cwd: cwd.to_path_buf(),
            source: Arc::new(error),
        })?;

        match self.shared.proxies.lock().entry(cwd.to_path_buf()) {
            // Another call was faster.
            Entry::Occupied(running) => Ok(running.get().clone()),
            Entry::Vacant(place) => {
                let root =
                    Root::start(cwd, LIMIT, self.shared.serves.clone(), |line| {
                        let listeners = self.shared.listeners.read();
                        Listeners(listeners.iter().map(|it| it(cwd, line)).collect())
                    });
                let root = root.map_err(|error| Error::NotStarted {
                    cwd: cwd.to_path_buf(),
                    source: Arc::new(error),
                })?;
                tracing::debug!(cwd = %cwd.display(), "the proxy of a folder starts");
                self.wake();
                Ok(place.insert(Arc::new(root)).clone())
            }
        }
    }

    /// Calls the proxy of the folder. One that has ended is an error of this call and is forgotten,
    /// so that the next call, as the button Retry makes, starts a new one.
    ///
    /// # Errors
    ///
    /// Those of [`Self::root`] and of `call`.
    pub fn ask<T>(
        &self,
        cwd: &Path,
        call: impl FnOnce(&Root) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let root = self.root(cwd)?;
        let answer = call(&root);
        if matches!(answer, Err(Error::Ended))
            && let Entry::Occupied(running) =
                self.shared.proxies.lock().entry(cwd.to_path_buf())
            && Arc::ptr_eq(running.get(), &root)
        {
            running.remove();
        }
        answer
    }

    /// Ends the proxies of the folder and of those inside it, as they are gone or no longer used.
    /// Another call for the folder would start a new one.
    pub fn close(&self, folder: &Path) {
        let mut proxies = self.shared.proxies.lock();
        let ended: Vec<_> = proxies
            .extract_if(|cwd, _| cwd.starts_with(folder))
            .collect();
        drop(proxies);
        drop(ended);
    }

    /// Ends all proxies and waits for their language servers, but not for longer than `limit`.
    pub fn end(&self, limit: Duration) {
        self.close(Path::new("/"));
        if !self.shared.serves.wait_for_end(limit) {
            tracing::warn!("a language server has not ended with the application");
        }
    }

    /// The window works over these folders now.
    pub fn show(&self, folders: &[PathBuf]) {
        *self.shared.shown.lock() = folders.iter().cloned().collect();
        self.wake();
    }

    /// Whether the window works over the folder.
    #[must_use]
    pub fn is_shown(&self, folder: &Path) -> bool {
        self.shared.shown.lock().contains(folder)
    }

    /// A proxy has started, for a folder that need not be shown.
    fn wake(&self) {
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
                let since = if is_used {
                    now
                } else {
                    *quiet.entry(cwd.clone()).or_insert(now)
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

#[cfg(test)]
mod tests {
    use parking_lot::MutexGuard;
    use rpc::RequestId;
    use rpc::core::{CoreNotification, CoreRpcHandler};
    use rpc::proxy::{
        Abilities, ProxyHandler, ProxyNotification, ProxyRequest, ProxyResponse,
        ProxyRpcHandler,
    };

    use super::*;

    /// The names of the folders whose proxies are listened to.
    #[derive(Clone, Default)]
    struct Heard(Arc<Mutex<Vec<String>>>);

    impl Heard {
        fn now(&self) -> MutexGuard<'_, Vec<String>> {
            self.0.lock()
        }

        /// Whether nobody listens to the folder, for which it waits.
        fn ends(&self, name: &str) -> bool {
            let started = Instant::now();
            while self.now().iter().any(|it| it == name) {
                if started.elapsed() > Duration::from_secs(20) {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            true
        }
    }

    /// A proxy that answers each question.
    struct Answers(ProxyRpcHandler);

    impl ProxyHandler for Answers {
        fn handle_notification(&mut self, _: ProxyNotification) {}

        fn handle_request(&mut self, id: RequestId, _: ProxyRequest) {
            let abilities = Abilities::default();
            let answer = ProxyResponse::GetAbilitiesResponse { abilities };
            self.0.handle_response(id, Ok(answer));
        }
    }

    struct Answering;

    impl Serves for Answering {
        fn handler(
            &self,
            _: CoreRpcHandler,
            rpc: ProxyRpcHandler,
        ) -> Box<dyn ProxyHandler> {
            Box::new(Answers(rpc))
        }

        fn wait_for_end(&self, _: Duration) -> bool {
            true
        }
    }

    struct Ear(Heard, String);

    impl Listener for Ear {
        fn hear(&mut self, _: &CoreNotification) {}
    }

    impl Drop for Ear {
        fn drop(&mut self) {
            self.0.now().retain(|it| *it != self.1);
        }
    }

    struct World {
        folder: tempfile::TempDir,
        roots: Roots,
        heard: Heard,
    }

    impl World {
        fn new(idle: Duration) -> Self {
            let folder = tempfile::tempdir().unwrap();
            let (roots, heard) =
                (Roots::new(idle, Arc::new(Answering)), Heard::default());
            let all = heard.clone();
            roots.listen(move |cwd, _| {
                let name = cwd.file_name().unwrap().to_str().unwrap().to_string();
                all.now().push(name.clone());
                Ear(all.clone(), name)
            });
            for name in ["a", "a/inside", "ab"] {
                fs::create_dir(folder.path().join(name)).unwrap();
            }
            Self {
                folder,
                roots,
                heard,
            }
        }

        fn ask(&self, name: &str) -> Result<(), Error> {
            let cwd = self.folder.path().join(name);
            let path = cwd.join("a.rs");
            let request = ProxyRequest::GetAbilities { path };
            self.roots.ask(&cwd, |root| root.request(request)).map(drop)
        }
    }

    #[test]
    fn a_proxy_runs_from_the_first_use_of_its_folder_until_it_is_closed() {
        let world = World::new(IDLE);
        let gone = world.ask("gone").unwrap_err();
        assert!(matches!(gone, Error::Folder { .. }));
        assert!(world.heard.now().is_empty(), "nothing was used yet");
        for name in ["a", "a", "a/inside", "ab"] {
            world.ask(name).unwrap();
        }
        assert_eq!(*world.heard.now(), ["a", "inside", "ab"]);

        // With what is inside of it, and not with what only begins the same.
        world.roots.close(&world.folder.path().join("a"));
        assert!(world.heard.ends("a") && world.heard.ends("inside"));
        assert_eq!(*world.heard.now(), ["ab"]);
        drop(world.roots);
        assert!(world.heard.ends("ab"));
    }

    #[test]
    fn after_a_proxy_has_ended_one_call_fails_and_the_next_starts_another() {
        let world = World::new(IDLE);
        world.ask("a").unwrap();
        // As if it had panicked: its threads end and nobody was told.
        let root = world.roots.root(&world.folder.path().join("a")).unwrap();
        root.line().shut_down();

        assert!(matches!(world.ask("a"), Err(Error::Ended)));
        world.ask("a").unwrap();
        assert!(
            !world
                .roots
                .root(root.cwd())
                .unwrap()
                .line()
                .is_same(&root.line())
        );
    }

    #[test]
    fn a_proxy_ends_when_nobody_needs_it_for_some_time() {
        let world = World::new(Duration::from_millis(20));
        let at = |name| world.folder.path().join(name);
        world.roots.show(&[at("a")]);
        world.ask("a").unwrap();
        world.ask("ab").unwrap();
        assert!(world.heard.ends("ab"));
        assert!(world.roots.running(&at("a")).is_some(), "it is shown");

        let held = world.roots.root(&at("a")).unwrap().a_use();
        world.roots.show(&[]);
        std::thread::sleep(Duration::from_millis(100));
        assert!(world.roots.running(&at("a")).is_some(), "it is used");
        drop(held);
        assert!(world.heard.ends("a"));
    }
}
