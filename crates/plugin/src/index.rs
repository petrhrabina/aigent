//! The list of the plugins that can be installed: `index.toml` in the folder of the repository that has
//! them.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use lsp::VoltID;
use serde::Deserialize;

use crate::error::Error;

/// What the list says of the plugins, and where it is.
pub(crate) struct Index {
    folder: PathBuf,
    entries: Vec<Entry>,
}

/// By what a changed list is told from the one before: the time of the change and the length.
pub(crate) type Stamp = (SystemTime, u64);

/// The stamp of the list in the folder, `None` when there is none that can be read.
pub(crate) fn stamp_of(folder: &Path) -> Option<Stamp> {
    // Why it cannot be read is told by who reads it.
    let about = fs::metadata(folder.join(NAME)).ok()?;
    Some((about.modified().ok()?, about.len()))
}

const NAME: &str = "index.toml";

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    plugin: Vec<Entry>,
}

/// One plugin of the list. The other fields of it are for people.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Entry {
    author: String,
    name: String,
    pub version: String,
    pub languages: Vec<String>,
    /// From the folder of the list.
    archive: PathBuf,
    /// In hexadecimal digits.
    pub sha256: String,
    replaces: Option<String>,
}

impl Entry {
    pub(crate) fn id(&self) -> VoltID {
        VoltID {
            author: self.author.clone(),
            name: self.name.clone(),
        }
    }

    /// `author.name` of the plugin that it is in place of.
    pub(crate) fn replaced(&self) -> Option<&str> {
        self.replaces.as_deref()
    }

    pub(crate) fn replaces(&self, id: &VoltID) -> bool {
        self.replaced() == Some(id.to_string().as_str())
    }

    /// The names become a folder, and the archive is to be one of the repository.
    fn check(&self) -> anyhow::Result<()> {
        let is_name = |it: &str| {
            !it.is_empty() && !it.starts_with('.') && !it.contains(['/', '\\', '\0'])
        };
        let id = self.id();
        anyhow::ensure!(
            is_name(&self.author) && is_name(&self.name),
            "{id:?} is no name of a plugin"
        );
        let mut parts = self.archive.components();
        anyhow::ensure!(
            parts.all(|part| matches!(part, Component::Normal(_))),
            "the archive of {id} is outside of the folder"
        );
        Ok(())
    }
}

impl Index {
    /// Reads the list in the folder.
    pub(crate) fn read(folder: &Path) -> Result<Self, Error> {
        let path = folder.join(NAME);
        let read = || {
            let file: File = toml::from_str(&fs::read_to_string(&path)?)?;
            file.plugin.iter().try_for_each(Entry::check)?;
            Ok(Self {
                folder: folder.to_path_buf(),
                entries: file.plugin,
            })
        };
        read().map_err(|error: anyhow::Error| Error::NoIndex {
            path: path.clone(),
            source: Arc::from(error.into_boxed_dyn_error()),
        })
    }

    /// The one that is for the language.
    pub(crate) fn for_language(&self, language: &str) -> Option<&Entry> {
        let mut entries = self.entries.iter();
        entries.find(|it| it.languages.iter().any(|it| it == language))
    }

    pub(crate) fn entry(&self, id: &VoltID) -> Option<&Entry> {
        self.entries.iter().find(|it| it.id() == *id)
    }

    pub(crate) fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub(crate) fn archive_of(&self, entry: &Entry) -> PathBuf {
        self.folder.join(&entry.archive)
    }
}
