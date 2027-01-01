//! The files on the disk: they are read at the start and again after each change, and a setting that is
//! changed in the window is written to its file.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::Duration;
use std::{io, thread};

use crossbeam_channel::{Receiver, unbounded};
use events::Sender;
use fs::{Depth, Watch};
use futures::channel::mpsc::UnboundedReceiver;
use parking_lot::Mutex;
use serde_json::Value;

use crate::{Configuration, Error, File, Files};

/// A program can write a file in more steps, what is there between them is not to be seen.
const GATHERING: Duration = Duration::from_millis(100);

const NEW_SETTINGS: &str = "\
# The settings of Aigent. Only what is different from the default needs to be here, the window of
# settings (cmd-,) writes it so too. A change is seen at once.
#
# [editor]
# font_size = 14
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
pub struct Places {
    /// `settings.toml`
    pub settings: PathBuf,
    /// `keymap.toml`
    pub keys: PathBuf,
}

/// The files on the disk. A copy is over the same ones.
#[derive(Clone)]
pub struct LocalFiles(Arc<Shared>);

struct Shared {
    places: Places,
    now: Mutex<Arc<Configuration>>,
    /// Held while a file is read or written, so that no change is made over an older text.
    working: Mutex<()>,
    changed: Sender<()>,
    /// The end of it ends the thread that reads the files again.
    watch: Mutex<Option<Watch>>,
}

impl LocalFiles {
    /// Reads the files. Without the watch the settings hold too, only a change by another program is
    /// not seen, which is written down.
    #[must_use]
    pub fn new(places: Places) -> Self {
        let shared = Arc::new(Shared {
            now: Mutex::default(),
            working: Mutex::new(()),
            changed: Sender::default(),
            watch: Mutex::default(),
            places,
        });
        // The watch begins first, so that nothing is missed.
        match shared.watch() {
            Ok(watch) => *shared.watch.lock() = Some(watch),
            Err(error) => {
                tracing::error!(%error, "a change of the settings will not be seen");
            }
        }
        shared.read_again();
        Self(shared)
    }
}

impl Files for LocalFiles {
    fn now(&self) -> Arc<Configuration> {
        self.0.now.lock().clone()
    }

    fn changed(&self) -> UnboundedReceiver<()> {
        self.0.changed.subscribe()
    }

    fn set(&self, key: &str, value: Option<&Value>) -> Result<(), Error> {
        let _working = self.0.working.lock();
        let path = &self.0.places.settings;
        let text = text_of(path).map_err(|error| Error::unreadable(path, error))?;
        let changed =
            crate::changed(&text, key, value).map_err(|problem| Error::Broken {
                path: path.clone(),
                problem,
            })?;
        if changed != text {
            fs::replace(path, &changed)
                .map_err(|error| Error::unwritable(path, error))?;
        }
        self.0.read();
        Ok(())
    }

    fn path(&self, file: File) -> Result<PathBuf, Error> {
        let (path, text) = match file {
            File::Settings => (&self.0.places.settings, NEW_SETTINGS),
            File::Keys => (&self.0.places.keys, NEW_KEYS),
        };
        let _working = self.0.working.lock();
        let made = fs::File::create_new(path)
            .and_then(|mut file| io::Write::write_all(&mut file, text.as_bytes()));
        match made {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
                Err(Error::unwritable(path, error))
            }
            _ => Ok(path.clone()),
        }
    }
}

impl Shared {
    /// Reads both files and tells when something is another. `working` is held.
    fn read(&self) {
        let [settings, keys] =
            [&self.places.settings, &self.places.keys].map(|path| {
                text_of(path)
                    .map_err(|error| format!("the file cannot be read: {error}"))
            });
        let last = self.now.lock().clone();
        let next = last.next(
            settings.as_deref().map_err(Clone::clone),
            keys.as_deref().map_err(Clone::clone),
        );
        if next == *last {
            return;
        }
        for (file, problems) in [
            (&self.places.settings, &next.settings_problems),
            (&self.places.keys, &next.keys_problems),
        ] {
            for problem in problems {
                tracing::warn!(file = %file.display(), %problem, "a mistake in a file of the user");
            }
        }
        *self.now.lock() = Arc::new(next);
        self.changed.send(&());
    }

    fn read_again(&self) {
        let _working = self.working.lock();
        self.read();
    }

    fn watch(self: &Arc<Self>) -> io::Result<Watch> {
        let (sender, changes) = unbounded();
        let mut folders = BTreeSet::new();
        let mut names = BTreeSet::<OsString>::new();
        for path in [&self.places.settings, &self.places.keys] {
            // A link is mostly to a folder with the settings of all programs. Its target is what changes.
            let target = fs::canonicalize(path).ok();
            for path in [Some(path.clone()), target].into_iter().flatten() {
                folders.extend(path.parent().map(Path::to_path_buf));
                names.extend(path.file_name().map(ToOwned::to_owned));
            }
        }
        let folders = folders.iter().map(PathBuf::as_path);
        // The database and the logs are in the same folder and change all the time, so only these names
        // are listened to.
        let watch = fs::watch(folders, Depth::Files, move |paths| {
            let mut touched = paths.iter().filter_map(|it| it.file_name());
            let is_ours = paths.is_empty() || touched.any(|it| names.contains(it));
            if is_ours && sender.send(()).is_err() {
                tracing::debug!(
                    "the settings changed at the end of the application"
                );
            }
        })?;
        let this = Arc::downgrade(self);
        thread::Builder::new()
            .name("settings".into())
            .spawn(move || follow(&changes, &this))?;
        Ok(watch)
    }
}

/// Until the watcher ends.
fn follow(changes: &Receiver<()>, files: &Weak<Shared>) {
    while changes.recv().is_ok() {
        while changes.recv_timeout(GATHERING).is_ok() {}
        let Some(files) = files.upgrade() else {
            return;
        };
        files.read_again();
    }
}

/// A file that is not there has no text.
fn text_of(path: &Path) -> io::Result<String> {
    Ok(fs::read_if_any(path)?.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use serde_json::json;

    use super::*;

    struct World {
        folder: tempfile::TempDir,
        files: LocalFiles,
    }

    fn world(settings: &str) -> World {
        let folder = tempfile::tempdir().unwrap();
        let places = Places {
            settings: folder.path().join("settings.toml"),
            keys: folder.path().join("keymap.toml"),
        };
        if !settings.is_empty() {
            fs::write(&places.settings, settings).unwrap();
        }
        let files = LocalFiles::new(places);
        World { folder, files }
    }

    impl World {
        fn text(&self) -> String {
            text_of(&self.folder.path().join("settings.toml")).unwrap()
        }

        fn wait_for(&self, is_there: impl Fn(&Configuration) -> bool) {
            let started = Instant::now();
            while !is_there(&self.files.now()) {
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
        assert!(world.files.now().settings.editor.wrap);
        let path = world.folder.path().join("settings.toml");
        fs::write(&path, "[editor]\ntab_width = 2\n").unwrap();
        world.wait_for(|it| it.settings.editor.tab_width == 2);
        assert!(!world.files.now().settings.editor.wrap);

        // As editors do it: a new file takes the place of the old one.
        let new = world.folder.path().join("new");
        fs::write(&new, "[editor\n").unwrap();
        fs::rename(&new, &path).unwrap();
        world.wait_for(|it| !it.settings_problems.is_empty());
        assert_eq!(world.files.now().settings.editor.tab_width, 2);

        let keys = "[[keys]]\nkey = \"f9\"\naction = \"aigent::Save\"\n";
        fs::write(world.folder.path().join("keymap.toml"), keys).unwrap();
        world.wait_for(|it| it.keys.len() == 1);
    }

    #[test]
    fn a_setting_is_written_beside_the_others_and_a_broken_file_is_left() {
        let world = world("# mine\n[editor]\nwrap = true # yes\n");
        let set =
            |key: &str, value: Option<Value>| world.files.set(key, value.as_ref());
        set("editor.tab_width", Some(json!(2))).unwrap();
        assert_eq!(
            world.text(),
            "# mine\n[editor]\nwrap = true # yes\ntab_width = 2\n"
        );
        // It holds at once, without the watch.
        assert_eq!(world.files.now().settings.editor.tab_width, 2);

        let broken = "[editor\nwrap = true\n";
        fs::write(world.folder.path().join("settings.toml"), broken).unwrap();
        let error = set("editor.wrap", None).unwrap_err();
        assert!(error.to_string().contains("line 1"), "{error}");
        assert_eq!(world.text(), broken);
    }

    #[test]
    fn a_link_to_the_settings_stays_a_link() {
        let world = world("");
        let elsewhere = tempfile::tempdir().unwrap();
        let target = elsewhere.path().join("mine.toml");
        fs::write(&target, "").unwrap();
        let link = world.folder.path().join("settings.toml");
        fs::symlink(&target, &link).unwrap();
        world.files.set("editor.wrap", Some(&json!(true))).unwrap();
        assert!(link.is_symlink());
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "[editor]\nwrap = true\n"
        );
    }

    #[test]
    fn a_file_to_write_in_is_made_once() {
        let world = world("");
        let file = |it| world.files.path(it).unwrap();
        for (kind, text) in [(File::Settings, NEW_SETTINGS), (File::Keys, NEW_KEYS)]
        {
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
