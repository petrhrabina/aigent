//! Made-up plugins: one in each state. Nothing of them runs, only their states change.

use std::sync::{Mutex, MutexGuard, PoisonError};

use events::Sender;
use futures::channel::mpsc::UnboundedReceiver;
use lsp::VoltID;
use plugin::{Error, List, ListSource, News, Plugin, PluginState, Store};

/// What is installed and what can be.
pub struct Plugins {
    list: Mutex<List>,
    news: Sender<News>,
}

/// The name in the list, the name for the user, the version, the languages and how it is.
type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    PluginState,
);

impl Default for Plugins {
    /// None, with a list that has none.
    fn default() -> Self {
        Self {
            list: Mutex::new(List {
                plugins: Vec::new(),
                source: ListSource::Read,
            }),
            news: Sender::default(),
        }
    }
}

impl Plugins {
    fn list(&self) -> MutexGuard<'_, List> {
        self.list.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One in each state, and one that has an update.
    pub(crate) fn fill(&self) {
        let failed = "It has stopped: it exited with code 1".to_string();
        let rows: [Row; 6] = [
            (
                "css",
                "CSS",
                "1.0.0",
                &["css", "scss"],
                PluginState::Installing,
            ),
            (
                "json",
                "JSON",
                "1.0.0",
                &["json"],
                PluginState::NotInstalled,
            ),
            ("php", "PHP", "1.2.0", &["php"], PluginState::Off),
            ("rust", "Rust", "1.0.0", &["rust"], PluginState::Running),
            ("sql", "SQL", "0.4.1", &["sql"], PluginState::Failed(failed)),
            (
                "typescript",
                "TypeScript",
                "2.1.0",
                &["typescript", "typescriptreact", "javascript"],
                PluginState::Sleeping,
            ),
        ];
        let plugins = rows.map(|(id, name, version, languages, state)| Plugin {
            id: VoltID {
                author: "aigent".to_string(),
                name: id.to_string(),
            },
            name: name.to_string(),
            version: version.to_string(),
            update: (id == "rust").then(|| "1.1.0".to_string()),
            languages: languages.iter().map(ToString::to_string).collect(),
            state,
        });
        self.list().plugins = plugins.into();
    }

    /// The list to install from is this one now. Nobody is told, as of a file on the disk.
    pub fn set_source(&self, source: ListSource) {
        self.list().source = source;
    }

    fn change(
        &self,
        id: &VoltID,
        change: impl FnOnce(&mut Plugin),
    ) -> Result<(), Error> {
        let mut list = self.list();
        let plugin = list.plugins.iter_mut().find(|it| it.id == *id);
        change(plugin.ok_or_else(|| Error::Unknown(id.to_string()))?);
        drop(list);
        self.news.send(&News::Changed);
        Ok(())
    }

    fn set(&self, id: &VoltID, state: PluginState) -> Result<(), Error> {
        self.change(id, |it| it.state = state)
    }
}

impl Store for Plugins {
    fn news(&self) -> UnboundedReceiver<News> {
        self.news.subscribe()
    }

    fn list(&self) -> List {
        self.list().clone()
    }

    fn install(&self, id: &VoltID) -> Result<(), Error> {
        self.change(id, |it| {
            if let Some(version) = it.update.take() {
                it.version = version;
            }
            if it.state == PluginState::NotInstalled {
                it.state = PluginState::Sleeping;
            }
        })
    }

    fn turn_off(&self, id: &VoltID) -> Result<(), Error> {
        self.set(id, PluginState::Off)
    }

    fn turn_on(&self, id: &VoltID) -> Result<(), Error> {
        self.set(id, PluginState::Sleeping)
    }

    fn restart(&self, id: &VoltID) -> Result<(), Error> {
        self.set(id, PluginState::Running)
    }

    fn remove(&self, id: &VoltID) -> Result<(), Error> {
        self.change(id, |it| {
            it.state = PluginState::NotInstalled;
            it.update = None;
        })
    }
}
