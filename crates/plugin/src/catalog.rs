//! The plugins of one folder: it starts one with the first open file that it is for, and ends it some time
//! after the last one.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

use crossbeam_channel::Receiver;
use lsp::{PluginSource, Plugins, Running, ServersRpc, VoltID};

use crate::{
    local::LocalPlugins,
    messages::{FolderMessage, FolderPlugins},
    volt::VoltMetadata,
    wasi::start_or_tell,
};

/// The plugins of one folder: which of them run, by the files that are open in it.
pub struct PluginCatalog {
    pub workspace: Option<PathBuf>,
    /// What is installed, for all folders.
    pub plugins: LocalPlugins,
    /// The number of this folder there.
    pub folder: u64,
    pub servers: ServersRpc,
    pub messages: Receiver<FolderMessage>,
    pub configurations: HashMap<String, HashMap<String, serde_json::Value>>,
    /// Those that may run and have nothing to do.
    pub unactivated_volts: HashMap<VoltID, VoltMetadata>,
    /// The volts that were started and not ended since. One can have failed.
    pub active: HashMap<VoltID, VoltMetadata>,
    /// Those of them that no open file needs, and when they end. Another file can come before that.
    pub idle: HashMap<VoltID, Instant>,
    /// How long a volt and its servers go on after the last file they are for was closed. A server
    /// reads the whole project at its start, so it is not to start with each opening of a file.
    pub rest: Duration,
    /// The volts for workspaces with files that this one did not have.
    pub without_files: HashSet<VoltID>,
}

/// See [`PluginCatalog::rest`]. In milliseconds, a test makes it shorter.
pub(crate) static REST: AtomicU64 = AtomicU64::new(2 * 60 * 1000);

/// The files of the workspace that are its own: what Git ignores, such as the packages it depends
/// on, says nothing about it.
fn files_of(workspace: &Path) -> ignore::Walk {
    ignore::WalkBuilder::new(workspace)
        .hidden(false)
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build()
}

impl PluginCatalog {
    /// None runs yet. They come once they are read from the disk.
    #[must_use]
    pub fn new(
        workspace: Option<PathBuf>,
        plugins: LocalPlugins,
        servers: ServersRpc,
    ) -> Self {
        let (own, messages) = FolderPlugins::new(servers.clone());
        Self {
            workspace,
            folder: plugins.enter(own),
            plugins,
            servers,
            messages,
            configurations: HashMap::new(),
            unactivated_volts: HashMap::new(),
            active: HashMap::new(),
            idle: HashMap::new(),
            rest: Duration::from_millis(REST.load(Ordering::Relaxed)),
            without_files: HashSet::new(),
        }
    }

    /// Ends what runs of `volt_id` and gives back what it was started from.
    fn end_active(
        &mut self,
        volt_id: &VoltID,
        running: &mut Running,
    ) -> Option<VoltMetadata> {
        running.end_all_of(volt_id);
        self.idle.remove(volt_id);
        self.plugins.on_run(self.folder, volt_id, false);
        self.active.remove(volt_id)
    }

    /// Ends the volts, which start again with the next file that needs them.
    fn give_back(&mut self, volts: &[VoltID], running: &mut Running) {
        for id in volts {
            if let Some(meta) = self.end_active(id, running) {
                self.unactivated_volts.insert(id.clone(), meta);
            }
        }
    }

    fn start_unactivated_volts(&mut self, to_be_activated: &[VoltID]) {
        for id in to_be_activated {
            if let Some(meta) = self.unactivated_volts.remove(id) {
                self.start(meta);
            }
        }
    }

    fn start(&mut self, meta: VoltMetadata) {
        self.active.insert(meta.id(), meta.clone());
        self.plugins.on_run(self.folder, &meta.id(), true);
        let workspace = self.workspace.clone();
        let configurations = self.configurations.get(&meta.name).cloned();
        tracing::debug!("{} starts", meta.id());
        let servers = self.servers.clone();
        thread::spawn(move || {
            start_or_tell(workspace, configurations, &servers, &meta);
        });
    }

    /// Starts the volts that have something to do now. None has before a document is open.
    fn check_unactivated_volts(&mut self, running: &Running) {
        if running.open_languages().next().is_none() {
            return;
        }
        let needed: Vec<VoltID> = self
            .unactivated_volts
            .iter()
            .filter(|(id, meta)| {
                let Some(activation) = &meta.activation else {
                    return false;
                };
                let mut open = running.open_languages();
                match &activation.language {
                    // What it is for is known, so what the workspace has says nothing more.
                    Some(named) if !named.is_empty() => {
                        open.any(|language| named.contains(language))
                    }
                    _ => {
                        activation.workspace_contains.as_ref().is_some_and(|globs| {
                            !self.without_files.contains(id)
                                && self.workspace_has(id, globs)
                        })
                    }
                }
            })
            .map(|(id, _)| id.clone())
            .collect();
        // The workspace can be large, so it is searched for the files of a volt only once.
        self.without_files.extend(
            self.unactivated_volts
                .iter()
                .filter(|(id, meta)| {
                    let activation = meta.activation.as_ref();
                    let named = activation.and_then(|it| it.language.as_ref());
                    named.is_none_or(Vec::is_empty) && !needed.contains(id)
                })
                .map(|(id, _)| id.clone()),
        );
        self.start_unactivated_volts(&needed);
    }

    /// Whether a file of the workspace fits one of the globs that the volt `id` activates on.
    fn workspace_has(&self, id: &VoltID, globs: &[String]) -> bool {
        let Some(workspace) = &self.workspace else {
            return false;
        };
        let mut builder = globset::GlobSetBuilder::new();
        for glob in globs {
            match globset::Glob::new(glob) {
                Ok(glob) => {
                    builder.add(glob);
                }
                Err(err) => tracing::warn!(
                    "the plugin {id} activates on {glob:?}, which is not a glob \
                     and is ignored: {err:#}"
                ),
            }
        }
        let matcher = match builder.build() {
            Ok(matcher) => matcher,
            Err(err) => {
                tracing::warn!(
                    "the globs the plugin {id} activates on could not be built \
                     and are ignored: {err:#}"
                );
                return false;
            }
        };
        !matcher.is_empty()
            && files_of(workspace).any(|entry| match entry {
                Ok(entry) => matcher.is_match(entry.path()),
                Err(err) => {
                    tracing::warn!(
                        "a part of the workspace could not be read while looking \
                         for what activates the plugin {id}: {err:#}"
                    );
                    false
                }
            })
    }

    fn handle(&mut self, message: FolderMessage, running: &mut Running) {
        match message {
            FolderMessage::Offer(volts) => {
                for volt in volts {
                    let id = volt.id();
                    // One that runs goes on.
                    if !self.active.contains_key(&id) {
                        self.unactivated_volts.insert(id, volt);
                    }
                }
            }
            FolderMessage::Stop(id) => {
                self.unactivated_volts.remove(&id);
                self.without_files.remove(&id);
                self.end_active(&id, running);
            }
            FolderMessage::Restart(volt) => {
                let id = volt.id();
                self.end_active(&id, running);
                self.unactivated_volts.insert(id, *volt);
            }
        }
        self.check_unactivated_volts(running);
    }
}

impl Drop for PluginCatalog {
    fn drop(&mut self) {
        self.plugins.leave(self.folder);
    }
}

impl PluginSource for LocalPlugins {
    fn of_folder(
        &self,
        workspace: Option<PathBuf>,
        servers: ServersRpc,
    ) -> Box<dyn Plugins> {
        Box::new(PluginCatalog::new(workspace, self.clone(), servers))
    }
}

impl Plugins for PluginCatalog {
    fn file_opened(&mut self, language: &str, running: &mut Running) {
        self.check_unactivated_volts(running);
        self.look_for_idle(running);
        self.plugins.want(language);
    }

    fn look_for_idle(&mut self, running: &Running) {
        let end = Instant::now() + self.rest;
        for (id, meta) in &self.active {
            let activation = meta.activation.as_ref();
            let is_needed = match activation.and_then(|it| it.language.as_ref()) {
                Some(named) if !named.is_empty() => {
                    let mut open = running.open_languages();
                    open.any(|language| named.contains(language))
                }
                _ => running.open_languages().next().is_some(),
            };
            if is_needed {
                self.idle.remove(id);
            } else {
                self.idle.entry(id.clone()).or_insert(end);
            }
        }
    }

    fn next_end(&self) -> Option<Instant> {
        self.idle.values().min().copied()
    }

    fn end_idle(&mut self, running: &mut Running) {
        let now = Instant::now();
        let ended = self.idle.iter().filter(|(_, end)| **end <= now);
        let ended: Vec<_> = ended.map(|(id, _)| id.clone()).collect();
        for id in &ended {
            tracing::debug!("{id} ends, no open file needs it");
        }
        self.give_back(&ended, running);
    }

    fn restart(&mut self, running: &mut Running) {
        let volts: Vec<_> = self.active.keys().cloned().collect();
        self.plugins.forget_failures(&volts);
        self.give_back(&volts, running);
        self.check_unactivated_volts(running);
    }

    fn is_wanted(&self, id: &VoltID) -> bool {
        // It can have been stopped or given back while it started.
        self.active.contains_key(id)
    }

    fn name_of(&self, id: &VoltID) -> Option<String> {
        self.active.get(id).map(|volt| volt.display_name.clone())
    }

    fn hear(&mut self, running: &mut Running) {
        while let Ok(message) = self.messages.try_recv() {
            self.handle(message, running);
        }
    }

    fn server_started(&mut self, id: &VoltID) {
        self.plugins.forget_failures(std::slice::from_ref(id));
    }

    fn failed(&mut self, id: &VoltID, why: &str) -> bool {
        self.plugins.on_failed(id, why)
    }
}
