//! The files of settings and keys, in memory only.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use futures::channel::mpsc::UnboundedReceiver;
use serde_json::Value;
use settings::{Configuration, Error, File};

use crate::MockBackend;

#[derive(Default)]
pub(crate) struct Written(Mutex<Texts>);

#[derive(Default)]
struct Texts {
    settings: String,
    keys: String,
    now: Arc<Configuration>,
}

impl Written {
    pub fn now(&self) -> Arc<Configuration> {
        self.with(|texts| texts.now.clone())
    }

    pub fn settings(&self) -> String {
        self.with(|texts| texts.settings.clone())
    }

    /// Both return whether something is another now.
    pub fn write(&self, settings: Option<&str>, keys: Option<&str>) -> bool {
        self.with(|texts| {
            if let Some(settings) = settings {
                texts.settings = settings.to_string();
            }
            if let Some(keys) = keys {
                texts.keys = keys.to_string();
            }
            let next = texts.now.next(Ok(&texts.settings), Ok(&texts.keys));
            let is_another = next != *texts.now;
            texts.now = Arc::new(next);
            is_another
        })
    }

    fn set(&self, key: &str, value: Option<&Value>) -> Result<bool, Error> {
        let changed = settings::changed(&self.settings(), key, value);
        let changed = changed.map_err(|problem| Error::Broken {
            path: "settings.toml".into(),
            problem,
        })?;
        Ok(self.write(Some(&changed), None))
    }

    fn with<T>(&self, act: impl FnOnce(&mut Texts) -> T) -> T {
        let texts = self.0.lock();
        act(&mut texts.unwrap_or_else(PoisonError::into_inner))
    }
}

impl settings::Files for MockBackend {
    fn now(&self) -> Arc<Configuration> {
        self.preferences.now()
    }

    fn changed(&self) -> UnboundedReceiver<()> {
        self.preferences_changed.subscribe()
    }

    fn set(&self, key: &str, value: Option<&Value>) -> Result<(), Error> {
        if self.preferences.set(key, value)? {
            self.preferences_changed.send(&());
        }
        Ok(())
    }

    /// They are in no folder, so nothing can open them.
    fn path(&self, file: File) -> Result<PathBuf, Error> {
        let path = match file {
            File::Settings => "settings.toml",
            File::Keys => "keymap.toml",
        };
        Err(Error::Unwritable {
            path: path.into(),
            source: Arc::new(std::io::ErrorKind::Unsupported.into()),
        })
    }
}
