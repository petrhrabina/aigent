//! The files of settings and keys, in memory only.

use std::sync::{Arc, Mutex, PoisonError};

use domain::{BackendError, Result};
use serde_json::Value;
use settings::Configuration;

#[derive(Default)]
pub(crate) struct Files(Mutex<Texts>);

#[derive(Default)]
struct Texts {
    settings: String,
    keys: String,
    now: Arc<Configuration>,
}

impl Files {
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

    pub fn set(&self, key: &str, value: Option<&Value>) -> Result<bool> {
        let changed = settings::changed(&self.settings(), key, value);
        let changed =
            changed.map_err(|problem| BackendError::refused(problem.to_string()))?;
        Ok(self.write(Some(&changed), None))
    }

    fn with<T>(&self, act: impl FnOnce(&mut Texts) -> T) -> T {
        let texts = self.0.lock();
        act(&mut texts.unwrap_or_else(PoisonError::into_inner))
    }
}
