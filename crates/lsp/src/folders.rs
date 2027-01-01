//! The folders whose language servers run: each starts with the first use of its folder and ends some
//! time after nobody needs it. Its servers take gigabytes.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use parking_lot::{Mutex, RwLock};
use process::Environment;

use crate::{
    NotServed,
    client::wait_for_servers,
    listeners::{Listener, Listeners},
    plugins::PluginSource,
    requests::ServersRpc,
    run::Run,
};

/// How long the servers of a folder stay after the window has left it. The user often comes back, and a
/// language server takes minutes to know a large project again.
pub const IDLE: Duration = Duration::from_mins(10);

/// Makes a listener for each folder that starts.
type Hears = Box<dyn Fn(&Path, &ServersRpc) -> Box<dyn Listener> + Send + Sync>;

/// The servers of all folders. A copy has the same ones.
#[derive(Clone)]
pub struct ServedFolders {
    shared: Arc<Shared>,
    /// Wakes the thread that ends them.
    keeper: Sender<()>,
}

struct Shared {
    /// By the folder, a main one or a worktree.
    runs: Mutex<HashMap<PathBuf, Arc<Run>>>,
    /// The folders that the window works over. Until it has told, each is taken for one of them.
    shown: Mutex<Option<HashSet<PathBuf>>>,
    /// Since when nobody needs them.
    quiet: Mutex<HashMap<PathBuf, Instant>>,
    listeners: RwLock<Vec<Hears>>,
    idle: Duration,
    environment: Environment,
    plugins: Arc<dyn PluginSource>,
}

impl ServedFolders {
    /// The servers of a folder end `idle` after nobody has needed them, see [`IDLE`]. `plugins` give
    /// them, and the programs that start get `environment`.
    #[must_use]
    pub fn new(
        idle: Duration,
        environment: Environment,
        plugins: Arc<dyn PluginSource>,
    ) -> Self {
        let (keeper, woken) = crossbeam_channel::unbounded();
        let shared = Arc::new(Shared {
            runs: Mutex::default(),
            shown: Mutex::default(),
            quiet: Mutex::default(),
            listeners: RwLock::default(),
            idle,
            environment,
            plugins,
        });
        let tidied = Arc::downgrade(&shared);
        let tidy = move || tidied.upgrade()?.tidy();
        if let Err(error) = keeper::start("idle folders", woken, tidy) {
            tracing::error!(%error, "the servers of folders will not end by themselves");
        }
        Self { shared, keeper }
    }

    /// Has each folder that starts from now on listened to. `listener` is called before the first
    /// question to it, and must not call back here.
    pub(crate) fn listen<L: Listener + 'static>(
        &self,
        listener: impl Fn(&Path, &ServersRpc) -> L + Send + Sync + 'static,
    ) {
        let listener: Hears =
            Box::new(move |cwd, servers| Box::new(listener(cwd, servers)));
        self.shared.listeners.write().push(listener);
    }

    /// Whether the servers of the folder can be asked.
    #[must_use]
    pub fn is_running(&self, cwd: &Path) -> bool {
        self.running(cwd).is_some()
    }

    /// The way to the servers of the folder when it runs. Others are not started.
    pub(crate) fn running(&self, cwd: &Path) -> Option<ServersRpc> {
        let runs = self.shared.runs.lock();
        let servers = runs.get(cwd)?.servers();
        (!servers.has_ended()).then(|| servers.clone())
    }

    /// Gets the folder ready, if it is not. No server starts before a file that it is for is open.
    ///
    /// # Errors
    ///
    /// [`NotServed::Folder`] when the folder cannot be read, [`NotServed::NotStarted`] when the system
    /// gives no thread.
    pub fn start(&self, cwd: &Path) -> Result<(), NotServed> {
        self.run(cwd).map(drop)
    }

    /// The same for an open document. `None` when they do not run and the window does not work over the folder:
    /// a file that another program changes out of sight is no reason to start them.
    pub(crate) fn join(&self, cwd: &Path) -> Result<Option<ServersRpc>, NotServed> {
        if let Some(servers) = self.running(cwd) {
            return Ok(Some(servers));
        }
        if !self.is_shown(cwd) {
            return Ok(None);
        }
        Ok(Some(self.run(cwd)?.servers().clone()))
    }

    fn run(&self, cwd: &Path) -> Result<Arc<Run>, NotServed> {
        let running = |runs: &HashMap<PathBuf, Arc<Run>>| {
            let run = runs.get(cwd).filter(|it| !it.servers().has_ended());
            run.cloned()
        };
        if let Some(run) = running(&self.shared.runs.lock()) {
            return Ok(run);
        }
        // A folder that is gone gets no threads. The look at a slow disk holds up no other folder.
        fs::read_dir(cwd).map_err(|error| NotServed::Folder {
            cwd: cwd.to_path_buf(),
            source: Arc::new(error),
        })?;

        let mut runs = self.shared.runs.lock();
        // Another call was faster.
        if let Some(run) = running(&runs) {
            return Ok(run);
        }
        let run = Run::start(
            cwd,
            self.shared.environment.clone(),
            self.shared.plugins.clone(),
            |servers| {
                let listeners = self.shared.listeners.read();
                Listeners(listeners.iter().map(|it| it(cwd, servers)).collect())
            },
        );
        let run = run.map_err(|error| NotServed::NotStarted {
            cwd: cwd.to_path_buf(),
            source: Arc::new(error),
        })?;
        tracing::debug!(cwd = %cwd.display(), "the servers of a folder can start");
        let run = Arc::new(run);
        // One that has ended by a panic goes with this.
        let ended = runs.insert(cwd.to_path_buf(), run.clone());
        drop(runs);
        drop(ended);
        self.wake();
        Ok(run)
    }

    /// Ends the servers of the folder and of those inside it, as they are gone or no longer used. An
    /// open document would start new ones with its next change or question.
    pub fn close(&self, folder: &Path) {
        let mut runs = self.shared.runs.lock();
        let ended: Vec<_> =
            runs.extract_if(|cwd, _| cwd.starts_with(folder)).collect();
        drop(runs);
        drop(ended);
    }

    /// Ends the servers of all folders and waits for them, but not for longer than `limit`.
    pub fn end(&self, limit: Duration) {
        self.close(Path::new("/"));
        if !wait_for_servers(limit) {
            tracing::warn!("a language server has not ended with the application");
        }
    }

    /// The window works over these folders now.
    pub fn show(&self, folders: &[PathBuf]) {
        *self.shared.shown.lock() = Some(folders.iter().cloned().collect());
        self.wake();
    }

    /// Whether the window works over the folder.
    #[must_use]
    pub fn is_shown(&self, folder: &Path) -> bool {
        let shown = self.shared.shown.lock();
        shown.as_ref().is_none_or(|it| it.contains(folder))
    }

    /// A folder has started, which need not be shown.
    fn wake(&self) {
        if self.keeper.send(()).is_err() {
            tracing::debug!("nobody ends the servers of idle folders");
        }
    }
}

impl Shared {
    /// Ends the folders that nobody has needed for long enough. Returns when to look again.
    fn tidy(&self) -> Option<Instant> {
        let (now, mut next) = (Instant::now(), None);
        let mut ended = Vec::new();
        {
            let mut runs = self.runs.lock();
            let (shown, mut quiet) = (self.shown.lock(), self.quiet.lock());
            quiet.retain(|cwd, _| runs.contains_key(cwd));
            runs.retain(|cwd, run| {
                if shown.as_ref().is_some_and(|it| it.contains(cwd)) {
                    quiet.remove(cwd);
                    return true;
                }
                // A call that runs holds it. Nobody says when it ends, so it is looked at again.
                let is_used = Arc::strong_count(run) > 1;
                if is_used {
                    quiet.remove(cwd);
                }
                let since = if is_used {
                    now
                } else {
                    *quiet.entry(cwd.clone()).or_insert(now)
                };
                let end = since + self.idle;
                if end <= now {
                    ended.push(run.clone());
                    return false;
                }
                next = Some(next.map_or(end, |next: Instant| next.min(end)));
                true
            });
        }
        for run in ended {
            let cwd = run.cwd().display();
            tracing::debug!(%cwd, "the servers of an idle folder end");
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{plugins::Nobody, said::Said};
    use parking_lot::MutexGuard;

    /// The names of the folders that are listened to.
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

    struct Ear(Heard, String);

    impl Listener for Ear {
        fn hear(&mut self, _: &Said) {}
    }

    impl Drop for Ear {
        fn drop(&mut self) {
            self.0.now().retain(|it| *it != self.1);
        }
    }

    struct World {
        folder: tempfile::TempDir,
        folders: ServedFolders,
        heard: Heard,
    }

    impl World {
        fn new(idle: Duration) -> Self {
            let folder = tempfile::tempdir().unwrap();
            let (folders, heard) = (
                ServedFolders::new(idle, Environment::inherited(), Arc::new(Nobody)),
                Heard::default(),
            );
            let all = heard.clone();
            folders.listen(move |cwd, _| {
                let name = cwd.file_name().unwrap().to_str().unwrap().to_string();
                all.now().push(name.clone());
                Ear(all.clone(), name)
            });
            for name in ["a", "a/inside", "ab"] {
                fs::create_dir(folder.path().join(name)).unwrap();
            }
            Self {
                folder,
                folders,
                heard,
            }
        }

        fn start(&self, name: &str) -> Result<(), NotServed> {
            self.folders.start(&self.folder.path().join(name))
        }
    }

    #[test]
    fn the_servers_run_from_the_first_use_of_its_folder_until_it_is_closed() {
        let world = World::new(IDLE);
        let gone = world.start("gone").unwrap_err();
        assert!(matches!(gone, NotServed::Folder { .. }));
        assert!(world.heard.now().is_empty(), "nothing was used yet");
        for name in ["a", "a", "a/inside", "ab"] {
            world.start(name).unwrap();
        }
        assert_eq!(*world.heard.now(), ["a", "inside", "ab"]);

        // With what is inside of it, and not with what only begins the same.
        world.folders.close(&world.folder.path().join("a"));
        assert!(world.heard.ends("a") && world.heard.ends("inside"));
        assert_eq!(*world.heard.now(), ["ab"]);
        drop(world.folders);
        assert!(world.heard.ends("ab"));
    }

    #[test]
    fn a_folder_whose_servers_have_ended_by_themselves_starts_again() {
        let world = World::new(IDLE);
        let at = world.folder.path().join("a");
        let servers = world.folders.join(&at).unwrap().unwrap();
        // As if they had panicked: the thread ends and nobody was told.
        servers.shutdown();
        assert!(!world.folders.is_running(&at));
        world.start("a").unwrap();
        assert!(world.folders.is_running(&at) && servers.has_ended());
    }

    #[test]
    fn a_folder_ends_when_nobody_needs_it_for_some_time() {
        let world = World::new(Duration::from_millis(20));
        let at = |name| world.folder.path().join(name);
        world.folders.show(&[at("a")]);
        world.start("a").unwrap();
        world.start("ab").unwrap();
        assert!(world.heard.ends("ab"));
        assert!(world.folders.is_running(&at("a")), "it is shown");

        // A document that is open there holds them no longer than the window does, and starts none.
        let _servers = world.folders.join(&at("a")).unwrap().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(world.folders.is_running(&at("a")), "it is shown");
        world.folders.show(&[]);
        assert!(world.heard.ends("a"));
        assert!(world.folders.join(&at("a")).unwrap().is_none());
        assert!(!world.folders.is_running(&at("a")));
        world.folders.show(&[at("a")]);
        assert!(world.folders.join(&at("a")).unwrap().is_some());
    }
}
