//! What the user has said of the plugins, and what holds after a restart too.

use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;

use lsp::VoltID;
use paths::Directory;
use serde::{Deserialize, Serialize};

/// By `author.name`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Choice {
    off: BTreeSet<String>,
    /// These are not installed again by themselves.
    removed: BTreeSet<String>,
}

/// The dot tells it from the folders of plugins.
fn path() -> io::Result<PathBuf> {
    Ok(Directory::plugins_directory()?.join(".choice.json"))
}

impl Choice {
    /// Nothing is chosen when there is no file. The same for a broken one, which is written down.
    pub(crate) fn read() -> Self {
        let read = path().and_then(fs::read);
        let text = match read {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Self::default();
            }
            Err(error) => {
                tracing::error!(%error, "which plugins are turned off cannot be read");
                return Self::default();
            }
        };
        serde_json::from_slice(&text).unwrap_or_else(|error| {
            tracing::error!(%error, "which plugins are turned off cannot be read");
            Self::default()
        })
    }

    pub(crate) fn save(&self) -> io::Result<()> {
        let text = serde_json::to_vec_pretty(self)?;
        fs::replace(&path()?, &text)
    }

    pub(crate) fn is_off(&self, id: &VoltID) -> bool {
        self.off.contains(&id.to_string())
    }

    /// Whether the user does not want it, so that it does not come by itself.
    pub(crate) fn is_unwanted(&self, id: &str) -> bool {
        self.off.contains(id) || self.removed.contains(id)
    }

    pub(crate) fn turn_off(&mut self, id: &VoltID) {
        self.off.insert(id.to_string());
    }

    pub(crate) fn remove(&mut self, id: &VoltID) {
        self.forget(id);
        self.removed.insert(id.to_string());
    }

    /// It is wanted again.
    pub(crate) fn forget(&mut self, id: &VoltID) {
        let id = id.to_string();
        self.off.remove(&id);
        self.removed.remove(&id);
    }
}
