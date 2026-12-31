//! The plugins on the disk, one for all folders: what is installed, turned off and removed. A folder is told
//! of each change and says what runs in it.
//!
//! ```text
//! the user, an opened file ─▶ LocalPlugins ─▶ FolderMessage ─▶ the PluginCatalog of each folder
//!                                  ▲                                   │
//!                                  └──── what runs, what has failed ───┘
//! ```

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use diagnostics::Call;
use events::Sender;
use futures::channel::mpsc::UnboundedReceiver;
use lsp::VoltID;
use parking_lot::{Mutex, RwLock};

use crate::{
    choice::Choice,
    error::Error,
    index::{Entry, Index, Stamp, stamp_of},
    install::{
        CHANGES_PLUGINS, FetchedVolt, checksum_of, installed_folder,
        remove_installed,
    },
    messages::{FolderMessage, FolderPlugins},
    store::{List, ListSource, News, Plugin, PluginState, Store},
    volt::VoltMetadata,
    wasi::{find_all_volts, load_volt},
};

/// The folder of the repository with the plugins, as the settings have it now.
type Source = Box<dyn Fn() -> Option<PathBuf> + Send + Sync>;

/// The languages that the user counts on, so that a missing plugin is worth a line in the journal. Of
/// others, such as a plain text, nobody expects it.
const EXPECTED: [&str; 5] = [
    "rust",
    "typescript",
    "typescriptreact",
    "javascript",
    "javascriptreact",
];

/// The plugins that are installed, for the servers of each folder. A copy has the same ones.
#[derive(Clone, Default)]
pub struct LocalPlugins(Arc<Shared>);

#[derive(Default)]
struct Shared {
    known: Mutex<Known>,
    source: RwLock<Option<Source>>,
    /// The folders of plugins that are not installed, as somebody works on them.
    extra_paths: Vec<PathBuf>,
    news: Sender<News>,
    /// Held by who writes the choice, so that an older one does not come over a newer one.
    saving: Mutex<()>,
}

#[derive(Default)]
struct Known {
    /// Whether the disk was read.
    is_read: bool,
    volts: HashMap<VoltID, VoltMetadata>,
    choice: Choice,
    /// With the number of the last install of each. An older one gives up.
    installing: HashMap<VoltID, (u64, Entry)>,
    installs: u64,
    /// Why they do not run. The user was told of these.
    failed: HashMap<VoltID, String>,
    folders: HashMap<u64, Folder>,
    last_folder: u64,
    /// The languages that were looked for in the list, by the folder with it, and which list it was. In one
    /// list it is done once, or a failure would be told with each file.
    asked: HashMap<(Option<PathBuf>, String), Option<Stamp>>,
}

/// A folder whose servers can run.
struct Folder {
    plugins: FolderPlugins,
    active: HashSet<VoltID>,
}

impl Known {
    /// Ends it in all folders.
    fn stop(&self, id: &VoltID) {
        for folder in self.folders.values() {
            folder.plugins.tell(FolderMessage::Stop(id.clone()));
        }
    }

    /// Lets it run in all folders, unless it is turned off or not there.
    fn offer(&self, id: &VoltID) {
        let volt = self.volts.get(id).filter(|it| self.may_run(it));
        let Some(volt) = volt else {
            return;
        };
        for folder in self.folders.values() {
            folder
                .plugins
                .tell(FolderMessage::Offer(vec![volt.clone()]));
        }
    }

    fn may_run(&self, volt: &VoltMetadata) -> bool {
        // A theme has nothing to run.
        volt.wasm.is_some() && !self.choice.is_off(&volt.id())
    }

    /// Whether the plugin of the list is to come by itself, as a file in its language was opened.
    fn wants(&self, entry: &Entry, language: &str) -> bool {
        let id = entry.id();
        if self.volts.contains_key(&id)
            || self.installing.contains_key(&id)
            || self.choice.is_unwanted(&id.to_string())
            || entry
                .replaced()
                .is_some_and(|it| self.choice.is_unwanted(it))
        {
            return false;
        }
        // The one that it is in place of does not count.
        !self
            .volts
            .values()
            .any(|it| is_for(it, language) && !entry.replaces(&it.id()))
    }

    /// Notes that the language is looked for in this list. Returns whether it is for the first time.
    fn ask(
        &mut self,
        source: Option<PathBuf>,
        language: &str,
        list: Option<Stamp>,
    ) -> bool {
        let asked = (source, language.to_string());
        self.asked.insert(asked, list) != Some(list)
    }

    /// Gives the install its number.
    fn begin(&mut self, entry: &Entry) -> u64 {
        self.installs += 1;
        self.installing
            .insert(entry.id(), (self.installs, entry.clone()));
        self.installs
    }

    /// Whether it was not removed or asked for once more since.
    fn is_current(&self, id: &VoltID, install: u64) -> bool {
        self.installing
            .get(id)
            .is_some_and(|(it, _)| *it == install)
    }

    fn state_of(&self, id: &VoltID) -> PluginState {
        if self.installing.contains_key(id) {
            PluginState::Installing
        } else if self.choice.is_off(id) {
            PluginState::Off
        } else if let Some(why) = self.failed.get(id) {
            PluginState::Failed(why.clone())
        } else if self.folders.values().any(|it| it.active.contains(id)) {
            PluginState::Running
        } else {
            PluginState::Sleeping
        }
    }
}

fn languages_of(volt: &VoltMetadata) -> &[String] {
    let activation = volt.activation.as_ref();
    let named = activation.and_then(|it| it.language.as_deref());
    named.unwrap_or_default()
}

fn is_for(volt: &VoltMetadata, language: &str) -> bool {
    languages_of(volt).iter().any(|it| it == language)
}

/// Those of the list that are not installed have no other name.
fn shown(id: &VoltID, entry: &Entry, state: PluginState) -> Plugin {
    Plugin {
        id: id.clone(),
        name: entry.id().name,
        version: entry.version.clone(),
        update: None,
        languages: entry.languages.clone(),
        state,
    }
}

impl LocalPlugins {
    /// `extra_paths` are folders of plugins that are not installed, as somebody works on them.
    #[must_use]
    pub fn new(extra_paths: Vec<PathBuf>) -> Self {
        Self(Arc::new(Shared {
            extra_paths,
            ..Shared::default()
        }))
    }

    /// Installs from now on from the folder that `source` says, which is asked each time. Without it, and
    /// for `None`, nothing is installed.
    pub fn install_from(
        &self,
        source: impl Fn() -> Option<PathBuf> + Send + Sync + 'static,
    ) {
        *self.0.source.write() = Some(Box::new(source));
    }

    fn source(&self) -> Option<PathBuf> {
        self.0.source.read().as_ref().and_then(|source| source())
    }

    fn say_changed(&self) {
        self.0.news.send(&News::Changed);
    }

    /// Reads what is on the disk, once.
    fn read(&self) {
        // Most calls end here, and wait for no install that goes on.
        if self.0.known.lock().is_read {
            return;
        }
        // A plugin that takes its place just now would be missing.
        let _alone = CHANGES_PLUGINS.lock();
        if self.0.known.lock().is_read {
            return;
        }
        let choice = Choice::read();
        let volts = find_all_volts(&self.0.extra_paths);
        let mut known = self.0.known.lock();
        known.choice = choice;
        known.volts = volts.into_iter().map(|it| (it.id(), it)).collect();
        known.is_read = true;
        drop(known);
        self.say_changed();
    }

    fn save(&self) -> Result<(), Error> {
        let _alone = self.0.saving.lock();
        let choice = self.0.known.lock().choice.clone();
        choice
            .save()
            .map_err(|error| Error::NotSaved(Arc::new(error)))
    }

    /// The number of a folder that starts. It hears of the plugins once they are read.
    pub(crate) fn enter(&self, plugins: FolderPlugins) -> u64 {
        let folder = {
            let mut known = self.0.known.lock();
            known.last_folder += 1;
            let active = HashSet::new();
            let folder = known.last_folder;
            known.folders.insert(folder, Folder { plugins, active });
            folder
        };
        let this = self.clone();
        thread::spawn(move || {
            this.read();
            let known = this.0.known.lock();
            // It can have ended meanwhile.
            if let Some(folder) = known.folders.get(&folder) {
                let volts = known.volts.values().filter(|it| known.may_run(it));
                let offer = FolderMessage::Offer(volts.cloned().collect());
                folder.plugins.tell(offer);
            }
        });
        folder
    }

    /// The folder has ended.
    pub(crate) fn leave(&self, folder: u64) {
        if self.0.known.lock().folders.remove(&folder).is_some() {
            self.say_changed();
        }
    }

    /// The plugin runs in the folder now, or does not any more.
    pub(crate) fn on_run(&self, folder: u64, id: &VoltID, runs: bool) {
        let is_news = {
            let mut known = self.0.known.lock();
            let folder = known.folders.get_mut(&folder);
            folder.is_some_and(|it| {
                if runs {
                    it.active.insert(id.clone())
                } else {
                    it.active.remove(id)
                }
            })
        };
        if is_news {
            self.say_changed();
        }
    }

    /// The plugin or its server does not run. Returns whether it is the first word of it since it was
    /// started by the user, in any folder.
    pub(crate) fn on_failed(&self, id: &VoltID, why: &str) -> bool {
        {
            let mut known = self.0.known.lock();
            if known.failed.contains_key(id) {
                return false;
            }
            known.failed.insert(id.clone(), why.to_string());
        }
        self.say_changed();
        true
    }

    /// They run, or are started again by the user, so the next failure is news.
    pub(crate) fn forget_failures(&self, ids: &[VoltID]) {
        let mut known = self.0.known.lock();
        let before = known.failed.len();
        known.failed.retain(|id, _| !ids.contains(id));
        let is_news = known.failed.len() != before;
        drop(known);
        if is_news {
            self.say_changed();
        }
    }

    /// A file in the language was opened. When no plugin is for it, the one of the list is installed.
    pub(crate) fn want(&self, language: &str) {
        let source = self.source();
        let list = source.as_deref().and_then(stamp_of);
        if !self.0.known.lock().ask(source.clone(), language, list) {
            return;
        }
        let (this, language) = (self.clone(), language.to_string());
        thread::spawn(move || {
            this.read();
            if let Err(error) = this.install_for(&language, source.clone()) {
                // One list is told once, whatever the languages.
                let is_told = matches!(error, Error::NoIndex { .. })
                    && !this.0.known.lock().ask(source, "", list);
                if !is_told {
                    this.0.news.send(&News::Failed(error));
                }
            }
        });
    }

    fn install_for(
        &self,
        language: &str,
        source: Option<PathBuf>,
    ) -> Result<(), Error> {
        if let Some(source) = source {
            let index = Index::read(&source)?;
            let entry = index.for_language(language).cloned();
            if let Some(entry) = entry {
                let install = {
                    let mut known = self.0.known.lock();
                    let is_wanted = known.wants(&entry, language);
                    is_wanted.then(|| known.begin(&entry))
                };
                return match install {
                    Some(install) => self.install_entry(&index, &entry, install),
                    None => Ok(()),
                };
            }
        }
        let known = self.0.known.lock();
        if EXPECTED.contains(&language)
            && !known.volts.values().any(|it| is_for(it, language))
        {
            tracing::warn!(
                "no plugin for {language} is installed, so its files have no \
                 completion, no definitions and no errors"
            );
        }
        Ok(())
    }

    fn install_entry(
        &self,
        index: &Index,
        entry: &Entry,
        install: u64,
    ) -> Result<(), Error> {
        self.say_changed();
        let id = entry.id();
        let name = id.to_string();
        let ended = Call::new("plugin", "install", &name).observe(|| {
            let fetched = FetchedVolt::fetch(entry, &index.archive_of(entry))?;
            self.exchange(entry, install, fetched)
        });
        {
            let mut known = self.0.known.lock();
            if known.is_current(&id, install) {
                known.installing.remove(&id);
            }
        }
        self.say_changed();
        ended
    }

    /// Puts it in the place of the version that is there, and of the plugin that it replaces.
    fn exchange(
        &self,
        entry: &Entry,
        install: u64,
        fetched: FetchedVolt,
    ) -> Result<(), Error> {
        let id = entry.id();
        let _alone = CHANGES_PLUGINS.lock();
        let old = {
            let mut known = self.0.known.lock();
            if !known.is_current(&id, install) {
                return Ok(());
            }
            known.stop(&id);
            known.volts.remove(&id)
        };
        let placed = fetched.put_in_place();
        let volt = match &placed {
            Ok(volt) => Some(volt.clone()),
            // It is there again, unless even that has failed.
            Err(_) => old.filter(is_there),
        };
        let replaced = {
            let known = self.0.known.lock();
            let mut volts = known.volts.keys();
            volts.find(|it| entry.replaces(it)).cloned()
        };
        // It ends before the new one starts, or two servers would look at one file.
        let given_way = match replaced {
            Some(replaced) if placed.is_ok() => self.give_way(&replaced),
            _ => Ok(()),
        };
        {
            let mut known = self.0.known.lock();
            known.failed.remove(&id);
            if let Some(volt) = volt {
                known.volts.insert(id.clone(), volt);
            }
            known.offer(&id);
        }
        placed.map_err(|error| Error::not_installed(id.to_string(), error))?;
        given_way
    }

    /// Removes a plugin that another one is in place of. One that cannot be removed is turned off, or it
    /// would run beside the new one after the next start. The caller holds [`CHANGES_PLUGINS`].
    fn give_way(&self, id: &VoltID) -> Result<(), Error> {
        let Err(error) = self.remove_from_disk(id) else {
            return Ok(());
        };
        self.0.known.lock().choice.turn_off(id);
        self.save()?;
        Err(error)
    }

    /// Ends the plugin and removes its folder. One that stays is not offered to the folders. The caller
    /// holds [`CHANGES_PLUGINS`].
    fn remove_from_disk(&self, id: &VoltID) -> Result<(), Error> {
        let volt = self.0.known.lock().volts.get(id).cloned();
        let volt = volt.ok_or_else(|| Error::Unknown(id.to_string()))?;
        let failed = |error| Error::not_removed(volt.display_name.clone(), error);
        let folder = installed_folder(&volt).map_err(failed)?;
        self.0.known.lock().stop(id);
        if let Some(folder) = folder {
            remove_installed(&folder).map_err(|error| failed(error.into()))?;
        }
        let mut known = self.0.known.lock();
        known.volts.remove(id);
        known.failed.remove(id);
        Ok(())
    }

    /// One that is installed, or an error that there is none.
    fn change(
        &self,
        id: &VoltID,
        change: impl FnOnce(&mut Known),
    ) -> Result<(), Error> {
        self.read();
        {
            let mut known = self.0.known.lock();
            if !known.volts.contains_key(id) && !known.installing.contains_key(id) {
                return Err(Error::Unknown(id.to_string()));
            }
            known.failed.remove(id);
            change(&mut known);
        }
        self.say_changed();
        Ok(())
    }
}

/// The version of the list, when the plugin is not from the archive that the list has now.
fn update_of(volt: &VoltMetadata, index: &Index) -> Option<String> {
    let entry = index.entry(&volt.id())?;
    let is_same = entry.version == volt.version && {
        let installed = volt.dir.as_deref().and_then(checksum_of);
        installed.is_some_and(|it| it.eq_ignore_ascii_case(&entry.sha256))
    };
    (!is_same).then(|| entry.version.clone())
}

/// Whether its folder has a plugin.
fn is_there(volt: &VoltMetadata) -> bool {
    volt.dir.as_ref().is_some_and(|dir| load_volt(dir).is_ok())
}

impl Store for LocalPlugins {
    fn news(&self) -> UnboundedReceiver<News> {
        self.0.news.subscribe()
    }

    fn list(&self) -> List {
        self.read();
        let (index, source) = match self.source().map(|it| Index::read(&it)) {
            None => (None, ListSource::NoFolder),
            Some(Ok(index)) => (Some(index), ListSource::Read),
            Some(Err(error)) => {
                // The user is told by who installs from it, or by who shows this.
                tracing::debug!(%error, "nothing can be installed");
                (None, ListSource::Unreadable(error.to_string()))
            }
        };
        let (volts, installing) = {
            let known = self.0.known.lock();
            let volts = known.volts.iter();
            let volts: Vec<_> = volts
                .map(|(id, volt)| (volt.clone(), known.state_of(id)))
                .collect();
            let coming = known.installing.iter();
            let coming = coming.filter(|(id, _)| !known.volts.contains_key(id));
            let coming: Vec<_> = coming
                .map(|(id, (_, entry))| shown(id, entry, PluginState::Installing))
                .collect();
            (volts, coming)
        };
        let installed = volts.into_iter().map(|(volt, state)| Plugin {
            id: volt.id(),
            name: volt.display_name.clone(),
            version: volt.version.clone(),
            update: index.as_ref().and_then(|index| update_of(&volt, index)),
            languages: languages_of(&volt).to_vec(),
            state,
        });
        let mut plugins: Vec<_> = installed.chain(installing).collect();
        for entry in index.iter().flat_map(Index::entries) {
            let id = entry.id();
            if !plugins.iter().any(|it| it.id == id) {
                plugins.push(shown(&id, entry, PluginState::NotInstalled));
            }
        }
        plugins.sort_by_key(|it| (it.name.to_lowercase(), it.id.to_string()));
        List { plugins, source }
    }

    fn install(&self, id: &VoltID) -> Result<(), Error> {
        self.read();
        let name = || id.to_string();
        let source = self.source().ok_or_else(|| Error::NoFolder(name()))?;
        let index = Index::read(&source)?;
        let entry = index.entry(id).ok_or_else(|| Error::Unknown(name()))?;
        let install = {
            let mut known = self.0.known.lock();
            if !known.volts.contains_key(id) {
                // One that was removed is a new one.
                known.choice.forget(id);
            }
            known.begin(entry)
        };
        let saved = self.save();
        self.install_entry(&index, entry, install)?;
        saved
    }

    fn turn_off(&self, id: &VoltID) -> Result<(), Error> {
        self.change(id, |known| {
            known.choice.turn_off(id);
            known.stop(id);
        })?;
        self.save()
    }

    fn turn_on(&self, id: &VoltID) -> Result<(), Error> {
        self.change(id, |known| {
            known.choice.forget(id);
            known.offer(id);
        })?;
        self.save()
    }

    fn restart(&self, id: &VoltID) -> Result<(), Error> {
        self.change(id, |known| {
            let volt = known.volts.get(id).filter(|it| known.may_run(it));
            for folder in known.folders.values() {
                if let Some(volt) = volt {
                    folder
                        .plugins
                        .tell(FolderMessage::Restart(Box::new(volt.clone())));
                }
            }
        })
    }

    fn remove(&self, id: &VoltID) -> Result<(), Error> {
        self.read();
        let _alone = CHANGES_PLUGINS.lock();
        let removed = self.remove_from_disk(id);
        {
            let mut known = self.0.known.lock();
            // An install that goes on would bring it back.
            let was_coming = known.installing.contains_key(id)
                && !matches!(removed, Err(Error::NotRemoved { .. }));
            if removed.is_ok() || was_coming {
                known.installing.remove(id);
                known.choice.remove(id);
            } else {
                known.volts.retain(|it, volt| it != id || is_there(volt));
                known.offer(id);
            }
            if was_coming && removed.is_err() {
                drop(known);
                self.say_changed();
                return self.save();
            }
        }
        self.say_changed();
        removed?;
        self.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Who shows the plugins reads them again with each change.
    #[test]
    fn a_failure_and_its_end_are_told_once() {
        let plugins = LocalPlugins::default();
        let mut news = plugins.news();
        let mut changes = || std::iter::from_fn(|| news.try_recv().ok()).count();
        let [failed, other] = ["failed", "other"].map(|name| VoltID {
            author: "test".to_string(),
            name: name.to_string(),
        });
        assert!(plugins.on_failed(&failed, "no"));
        assert_eq!(changes(), 1);
        assert!(!plugins.on_failed(&failed, "no"));
        plugins.forget_failures(std::slice::from_ref(&other));
        assert_eq!(changes(), 0);
        plugins.forget_failures(&[failed, other]);
        assert_eq!(changes(), 1);
    }
}
