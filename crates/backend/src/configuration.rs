//! The settings and the keys of the user: their files are read at the start and again after each change,
//! and a setting that is changed in the window is written to its file.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;
use std::{fs, io, thread};

use crossbeam_channel::{Receiver, Sender, unbounded};
use domain::{BackendError, BackendEvent, ConfigurationFile, EventSender, Result};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use parking_lot::Mutex;
use serde_json::Value;
use settings::Configuration;

/// A program can write a file in more steps, what is there between them is not to be seen.
const GATHERING: Duration = Duration::from_millis(100);

const NEW_SETTINGS: &str = "\
# The settings of Aigent. Only what is different from the default needs to be here, the window of
# settings (cmd-,) writes it so too. A change is seen at once.
#
# [editor]
# font-size = 14
";

const NEW_KEYS: &str = "\
# The keys of Aigent, they come over the default ones. The names of the actions and their keys are in
# the settings (cmd-,) on the page Keys. A change holds at once.
#
# [[keys]]
# key = \"cmd-k cmd-b\"
# action = \"aigent::ToggleSidebar\"
#
# With - before the action the key does it no more:
#
# [[keys]]
# key = \"cmd-b\"
# action = \"-aigent::ToggleSidebar\"
#
# context = \"Terminal\" or context = \"Input && mode == editor\" makes it hold only there.
";

/// Where the files are. They need not be there, their folders do.
#[derive(Clone, Debug)]
pub struct ConfigurationFiles {
    pub settings: PathBuf,
    pub keys: PathBuf,
}

pub(crate) struct Configured {
    files: ConfigurationFiles,
    now: Mutex<Arc<Configuration>>,
    /// Held while a file is read or written, so that no change is made over an older text.
    working: Mutex<()>,
    events: EventSender,
    /// The end of it ends the thread that reads the files again.
    watcher: Mutex<Option<RecommendedWatcher>>,
}

impl Configured {
    /// Reads the files. Without the watch the settings hold too, only a change by another program is
    /// not seen, which is written down.
    pub fn start(files: ConfigurationFiles, events: EventSender) -> Arc<Self> {
        let configured = Arc::new(Self {
            now: Mutex::default(),
            working: Mutex::new(()),
            events,
            watcher: Mutex::default(),
            files,
        });
        // The watch begins first, so that nothing is missed.
        match configured.watch() {
            Ok(watcher) => *configured.watcher.lock() = Some(watcher),
            Err(error) => {
                tracing::error!(%error, "a change of the settings will not be seen");
            }
        }
        configured.read_again();
        configured
    }

    pub fn now(&self) -> Arc<Configuration> {
        self.now.lock().clone()
    }

    /// Reads both files and tells when something is another. `working` is held.
    fn read(&self) {
        let [settings, keys] =
            [&self.files.settings, &self.files.keys].map(|path| {
                text_of(path)
                    .map_err(|error| format!("the file cannot be read: {error}"))
            });
        let last = self.now();
        let next = last.next(
            settings.as_deref().map_err(Clone::clone),
            keys.as_deref().map_err(Clone::clone),
        );
        if next == *last {
            return;
        }
        for (file, problems) in [
            (&self.files.settings, &next.settings_problems),
            (&self.files.keys, &next.keys_problems),
        ] {
            for problem in problems {
                tracing::warn!(file = %file.display(), %problem, "a mistake in a file of the user");
            }
        }
        *self.now.lock() = Arc::new(next);
        self.events.send(&BackendEvent::ConfigurationChanged);
    }

    fn read_again(&self) {
        let _working = self.working.lock();
        self.read();
    }

    pub fn set(&self, key: &str, value: Option<&Value>) -> Result<()> {
        let _working = self.working.lock();
        let path = &self.files.settings;
        let text = text_of(path).map_err(|error| {
            BackendError::failed("The file of settings cannot be read", error)
        })?;
        let changed = settings::changed(&text, key, value).map_err(|problem| {
            BackendError::refused(format!(
                "{} has a mistake, so nothing was written to it: {problem}",
                path.display()
            ))
        })?;
        if changed != text {
            write(path, &changed).map_err(|error| {
                BackendError::failed("The file of settings cannot be written", error)
            })?;
        }
        self.read();
        Ok(())
    }

    pub fn file(&self, file: ConfigurationFile) -> Result<PathBuf> {
        let (path, text) = match file {
            ConfigurationFile::Settings => (&self.files.settings, NEW_SETTINGS),
            ConfigurationFile::Keys => (&self.files.keys, NEW_KEYS),
        };
        let _working = self.working.lock();
        let made = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path);
        let made = made
            .and_then(|mut file| io::Write::write_all(&mut file, text.as_bytes()));
        match made {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
                Err(BackendError::failed(
                    format!("{} cannot be made", path.display()),
                    error,
                ))
            }
            _ => Ok(path.clone()),
        }
    }

    fn watch(self: &Arc<Self>) -> io::Result<RecommendedWatcher> {
        let (sender, changes) = unbounded();
        let mut folders = BTreeSet::new();
        let mut names = BTreeSet::new();
        for path in [&self.files.settings, &self.files.keys] {
            // A link is mostly to a folder with the settings of all programs. Its target is what changes.
            let target = fs::canonicalize(path).ok();
            for path in [Some(path.clone()), target].into_iter().flatten() {
                folders.extend(path.parent().map(Path::to_path_buf));
                names.extend(path.file_name().map(ToOwned::to_owned));
            }
        }
        let mut watcher = watcher(names, sender).map_err(io::Error::other)?;
        for folder in &folders {
            let watched = watcher.watch(folder, RecursiveMode::NonRecursive);
            watched.map_err(io::Error::other)?;
        }
        let this = Arc::downgrade(self);
        thread::Builder::new()
            .name("settings".into())
            .spawn(move || follow(&changes, &this))?;
        Ok(watcher)
    }
}

/// The database and the logs are in the same folder and change all the time, so only these names are
/// listened to.
fn watcher(
    names: BTreeSet<OsString>,
    changes: Sender<()>,
) -> notify::Result<RecommendedWatcher> {
    notify::recommended_watcher(move |event: notify::Result<Event>| {
        let is_ours = match event {
            Ok(event) if matches!(event.kind, EventKind::Access(_)) => false,
            Ok(event) => {
                let mut paths = event.paths.iter().filter_map(|it| it.file_name());
                event.paths.is_empty() || paths.any(|it| names.contains(it))
            }
            Err(error) => {
                tracing::warn!(%error, "a change of the settings may be missed");
                true
            }
        };
        if is_ours && changes.send(()).is_err() {
            tracing::debug!("the settings changed at the end of the application");
        }
    })
}

/// Until the watcher ends.
fn follow(changes: &Receiver<()>, configured: &Weak<Configured>) {
    while changes.recv().is_ok() {
        while changes.recv_timeout(GATHERING).is_ok() {}
        let Some(configured) = configured.upgrade() else {
            return;
        };
        configured.read_again();
    }
}

/// A file that is not there has no text.
fn text_of(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        read => read,
    }
}

/// Puts a whole new file in the place of the old one, so that nobody reads a half of it. A link stays,
/// its target is written.
fn write(path: &Path, text: &str) -> io::Result<()> {
    let path = match fs::canonicalize(path) {
        Ok(target) => target,
        Err(error) if error.kind() == io::ErrorKind::NotFound => path.to_path_buf(),
        Err(error) => return Err(error),
    };
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.new", std::process::id()));
    let new = path.with_file_name(name);
    let written = fs::write(&new, text).and_then(|()| {
        match fs::metadata(&path) {
            Ok(old) => fs::set_permissions(&new, old.permissions())?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        fs::rename(&new, &path)
    });
    if written.is_err()
        && let Err(error) = fs::remove_file(&new)
    {
        tracing::debug!(%error, "no new file of settings is left");
    }
    written
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use serde_json::json;

    use super::*;

    struct World {
        folder: tempfile::TempDir,
        configured: Arc<Configured>,
    }

    fn world(settings: &str) -> World {
        let folder = tempfile::tempdir().unwrap();
        let files = ConfigurationFiles {
            settings: folder.path().join("settings.toml"),
            keys: folder.path().join("keymap.toml"),
        };
        if !settings.is_empty() {
            fs::write(&files.settings, settings).unwrap();
        }
        let configured = Configured::start(files, EventSender::default());
        World { folder, configured }
    }

    impl World {
        fn text(&self) -> String {
            text_of(&self.folder.path().join("settings.toml")).unwrap()
        }

        fn wait_for(&self, is_there: impl Fn(&Configuration) -> bool) {
            let started = Instant::now();
            while !is_there(&self.configured.now()) {
                assert!(
                    started.elapsed() < Duration::from_secs(20),
                    "it never came"
                );
                thread::sleep(Duration::from_millis(10));
            }
        }
    }

    #[test]
    fn a_change_by_another_program_is_seen() {
        let world = world("[editor]\nwrap = true\n");
        assert!(world.configured.now().settings.editor.wrap);
        let path = world.folder.path().join("settings.toml");
        fs::write(&path, "[editor]\ntab-width = 2\n").unwrap();
        world.wait_for(|it| it.settings.editor.tab_width == 2);
        assert!(!world.configured.now().settings.editor.wrap);

        // As editors do it: a new file takes the place of the old one.
        let new = world.folder.path().join("new");
        fs::write(&new, "[editor\n").unwrap();
        fs::rename(&new, &path).unwrap();
        world.wait_for(|it| !it.settings_problems.is_empty());
        assert_eq!(world.configured.now().settings.editor.tab_width, 2);

        let keys = "[[keys]]\nkey = \"f9\"\naction = \"aigent::Save\"\n";
        fs::write(world.folder.path().join("keymap.toml"), keys).unwrap();
        world.wait_for(|it| it.keys.len() == 1);
    }

    #[test]
    fn a_setting_is_written_beside_the_others_and_a_broken_file_is_left() {
        let world = world("# mine\n[editor]\nwrap = true # yes\n");
        let set = |key: &str, value: Option<Value>| {
            world.configured.set(key, value.as_ref())
        };
        set("editor.tab-width", Some(json!(2))).unwrap();
        assert_eq!(
            world.text(),
            "# mine\n[editor]\nwrap = true # yes\ntab-width = 2\n"
        );
        // It holds at once, without the watch.
        assert_eq!(world.configured.now().settings.editor.tab_width, 2);

        let broken = "[editor\nwrap = true\n";
        fs::write(world.folder.path().join("settings.toml"), broken).unwrap();
        let error = set("editor.wrap", None).unwrap_err();
        assert!(error.message.contains("line 1"), "{error}");
        assert_eq!(world.text(), broken);
    }

    #[test]
    fn a_link_to_the_settings_stays_a_link() {
        let world = world("");
        let elsewhere = tempfile::tempdir().unwrap();
        let target = elsewhere.path().join("mine.toml");
        fs::write(&target, "").unwrap();
        let link = world.folder.path().join("settings.toml");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        world
            .configured
            .set("editor.wrap", Some(&json!(true)))
            .unwrap();
        assert!(link.is_symlink());
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "[editor]\nwrap = true\n"
        );
    }

    #[test]
    fn a_file_to_write_in_is_made_once() {
        let world = world("");
        let file = |it| world.configured.file(it).unwrap();
        for (kind, text) in [
            (ConfigurationFile::Settings, NEW_SETTINGS),
            (ConfigurationFile::Keys, NEW_KEYS),
        ] {
            let path = file(kind);
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
            fs::write(&path, "# mine\n").unwrap();
            assert_eq!(fs::read_to_string(file(kind)).unwrap(), "# mine\n");
        }
        // What is in a new file is an example, it changes nothing and has no mistake.
        let configuration =
            Configuration::default().next(Ok(NEW_SETTINGS), Ok(NEW_KEYS));
        assert_eq!(configuration, Configuration::default());
    }
}
