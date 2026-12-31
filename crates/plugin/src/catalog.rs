use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow};
use crossbeam_channel::{Receiver, Sender};
use lsp::{Plugins, Running, ServersRpc, VoltID};
use paths::Directory;

use crate::{
    install::{
        CHANGES_PLUGINS, FetchedVolt, installed_folder, remove_installed,
        tell_not_uninstalled,
    },
    volt::{VoltInfo, VoltMetadata},
    wasi::{
        find_all_volts, find_volt, reason, start_or_tell, tell_not_started,
        volt_icon,
    },
};

/// What a plugin of a folder has come to.
#[derive(Clone, Debug)]
pub enum News {
    /// It was found or installed. With its icon, if it has one.
    Installed(VoltMetadata, Option<Vec<u8>>),
    /// It could not be installed or updated, and why.
    NotInstalled(VoltInfo, String),
    /// It was uninstalled.
    Removed(VoltInfo),
}

pub enum PluginCatalogNotification {
    UnactivatedVolts(Vec<VoltMetadata>),
    InstallVolt(VoltInfo),
    /// What the install of this number has fetched, or why it has nothing.
    VoltFetched(VoltInfo, u64, Result<FetchedVolt>),
    /// The version that the install of this number has put in its place, or why it could not.
    VoltInPlace(VoltInfo, u64, Result<VoltMetadata>),
    /// An uninstall has dropped an install or update of the volt, and then failed itself.
    InstallDropped(VoltInfo),
    StopVolt(VoltInfo),
    EnableVolt(VoltInfo),
    ReloadVolt(VoltMetadata),
    RemoveVolt(VoltMetadata),
}

/// The way to the plugins of one folder. A copy leads to the same ones.
#[derive(Clone)]
pub struct PluginsRpc {
    pub servers: ServersRpc,
    pub news: events::Sender<News>,
    tx: Sender<PluginCatalogNotification>,
}

impl PluginsRpc {
    /// Also gives what the catalog is to read. `news` takes what the plugins come to.
    #[must_use]
    pub fn new(
        servers: ServersRpc,
        news: events::Sender<News>,
    ) -> (Self, Receiver<PluginCatalogNotification>) {
        let (tx, rx) = crossbeam_channel::unbounded();
        (Self { servers, news, tx }, rx)
    }

    fn send(&self, notification: PluginCatalogNotification) -> Result<()> {
        self.tx
            .send(notification)
            .map_err(|_| anyhow!("the plugins of the folder have ended"))?;
        self.servers.wake_plugins();
        Ok(())
    }

    /// Tells the catalog, from a thread that has no one else to tell.
    pub fn tell(&self, notification: PluginCatalogNotification) {
        if let Err(err) = self.send(notification) {
            tracing::error!("{:?}", err);
        }
    }

    /// Hands over plugins that wait for what activates them.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub(crate) fn unactivated_volts(&self, volts: Vec<VoltMetadata>) -> Result<()> {
        self.send(PluginCatalogNotification::UnactivatedVolts(volts))
    }

    /// Downloads the plugin and starts it.
    pub fn install_volt(&self, volt: VoltInfo) {
        self.tell(PluginCatalogNotification::InstallVolt(volt));
    }

    /// Ends the plugin and its servers. It starts no more until it is enabled.
    pub fn disable_volt(&self, volt: VoltInfo) {
        self.tell(PluginCatalogNotification::StopVolt(volt));
    }

    /// Ends the plugin and deletes its folder.
    pub fn remove_volt(&self, volt: VoltMetadata) {
        self.tell(PluginCatalogNotification::RemoveVolt(volt));
    }

    /// Ends the plugin and starts it again.
    pub fn reload_volt(&self, volt: VoltMetadata) {
        self.tell(PluginCatalogNotification::ReloadVolt(volt));
    }

    /// Starts a plugin that was disabled.
    pub fn enable_volt(&self, volt: VoltInfo) {
        self.tell(PluginCatalogNotification::EnableVolt(volt));
    }
}

pub struct PluginCatalog {
    pub workspace: Option<PathBuf>,
    pub plugin_rpc: PluginsRpc,
    pub messages: Receiver<PluginCatalogNotification>,
    pub plugin_configurations: HashMap<String, HashMap<String, serde_json::Value>>,
    pub unactivated_volts: HashMap<VoltID, VoltMetadata>,
    /// The volts that were started and not ended since. One can have failed.
    pub active: HashMap<VoltID, VoltMetadata>,
    /// Those of them that no open file needs, and when they end. Another file can come before that.
    pub idle: HashMap<VoltID, Instant>,
    /// How long a volt and its servers go on after the last file they are for was closed. A server
    /// reads the whole project at its start, so it is not to start with each opening of a file.
    pub rest: Duration,
    /// The volts that are turned off, and those removed since the start. One can still be on its way to start.
    pub stopped: HashSet<VoltID>,
    /// The volts removed since the start: one that is installed again is a new one.
    pub removed: HashSet<VoltID>,
    /// The volts that are being fetched or put in their place, each with the number of its last
    /// install.
    pub installing: HashMap<VoltID, u64>,
    pub installs: u64,
    /// The volts for workspaces with files that this one did not have.
    pub without_files: HashSet<VoltID>,
    /// The languages that the installed volts name, `None` until those are read.
    pub known_languages: Option<HashSet<String>>,
    pub extra_plugin_paths: Vec<PathBuf>,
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

/// Hands over the plugins that are on the disk, and tells of them.
fn load_all_volts(
    plugin_rpc: &PluginsRpc,
    extra_plugin_paths: &[PathBuf],
    disabled_volts: &[VoltID],
) {
    let all_volts = find_all_volts(extra_plugin_paths);
    let volts = all_volts
        .into_iter()
        .filter_map(|meta| {
            meta.wasm.as_ref()?;
            let icon = volt_icon(&meta);
            plugin_rpc.news.send(&News::Installed(meta.clone(), icon));
            if disabled_volts.contains(&meta.id()) {
                return None;
            }
            Some(meta)
        })
        .collect();
    // The catalog has ended, which is all that can go wrong here.
    if let Err(err) = plugin_rpc.unactivated_volts(volts) {
        tracing::debug!(
            "the folder was closed before its plugins were found: {err}"
        );
    }
}

/// Uninstalls `volt`, which has been stopped, from its `installed` folder, and tells how that went.
fn remove_volt(
    plugins: &PluginsRpc,
    volt: &VoltMetadata,
    installed: Option<PathBuf>,
) -> bool {
    let _alone = CHANGES_PLUGINS.lock();
    let removed = installed.map_or(Ok(()), |installed| remove_installed(&installed));
    match &removed {
        Ok(()) => plugins.news.send(&News::Removed(volt.info())),
        Err(err) => tell_not_uninstalled(&plugins.servers.sayer, volt, err),
    }
    removed.is_ok()
}

impl PluginCatalog {
    pub fn new(
        workspace: Option<PathBuf>,
        disabled_volts: Vec<VoltID>,
        extra_plugin_paths: Vec<PathBuf>,
        plugin_configurations: HashMap<String, HashMap<String, serde_json::Value>>,
        servers: ServersRpc,
        news: events::Sender<News>,
    ) -> Self {
        let (plugin_rpc, messages) = PluginsRpc::new(servers, news);
        let plugin = Self {
            workspace,
            plugin_rpc: plugin_rpc.clone(),
            plugin_configurations,
            messages,
            unactivated_volts: HashMap::new(),
            active: HashMap::new(),
            idle: HashMap::new(),
            rest: Duration::from_millis(REST.load(Ordering::Relaxed)),
            stopped: disabled_volts.iter().cloned().collect(),
            removed: HashSet::new(),
            installing: HashMap::new(),
            installs: 0,
            without_files: HashSet::new(),
            known_languages: None,
            extra_plugin_paths: extra_plugin_paths.clone(),
        };

        thread::spawn(move || {
            load_all_volts(&plugin_rpc, &extra_plugin_paths, &disabled_volts);
        });

        plugin
    }

    /// Ends `volt_id`, whatever it has got to, and lets it start no more until it is let again.
    fn stop_volt(&mut self, volt_id: &VoltID, running: &mut Running) {
        self.stopped.insert(volt_id.clone());
        self.unactivated_volts.remove(volt_id);
        self.end_active(volt_id, running);
    }

    /// Ends what runs of `volt_id` and gives back what it was started from.
    fn end_active(
        &mut self,
        volt_id: &VoltID,
        running: &mut Running,
    ) -> Option<VoltMetadata> {
        running.end_all_of(volt_id);
        self.idle.remove(volt_id);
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
        let workspace = self.workspace.clone();
        let configurations = self.plugin_configurations.get(&meta.name).cloned();
        tracing::debug!("{} starts", meta.id());
        let plugin_rpc = self.plugin_rpc.clone();
        thread::spawn(move || {
            start_or_tell(workspace, configurations, &plugin_rpc.servers, &meta);
        });
    }

    fn tell_not_installed(&self, volt: VoltInfo, err: &anyhow::Error) {
        // The user is told with the plugin. A failure to download is of the network or the server.
        tracing::warn!("{} is not installed: {err:?}", volt.id());
        let failed = News::NotInstalled(volt, reason(err));
        self.plugin_rpc.news.send(&failed);
    }

    /// Writes down why a file of a language that the user counts on has no completion. Of the others
    /// nobody expects it, and each text file would be a problem.
    fn tell_without_plugin(&self, language_id: &str) {
        const EXPECTED: [&str; 5] = [
            "rust",
            "typescript",
            "typescriptreact",
            "javascript",
            "javascriptreact",
        ];
        let Some(known) = &self.known_languages else {
            return;
        };
        if EXPECTED.contains(&language_id) && !known.contains(language_id) {
            self.plugin_rpc.servers.sayer.log(
                lsp::LogLevel::Warn,
                format!(
                    "no plugin for {language_id} is installed, so its files have no \
                     completion, no definitions and no errors"
                ),
                Some("plugin::catalog".to_string()),
            );
        }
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

    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each message, and all it does is to pass it on"
    )]
    pub fn handle_notification(
        &mut self,
        notification: PluginCatalogNotification,
        running: &mut Running,
    ) {
        use PluginCatalogNotification::{
            EnableVolt, InstallDropped, InstallVolt, ReloadVolt, RemoveVolt,
            StopVolt, UnactivatedVolts, VoltFetched, VoltInPlace,
        };
        match notification {
            UnactivatedVolts(volts) => {
                tracing::debug!("UnactivatedVolts {:?}", volts);
                let known = self.known_languages.get_or_insert_default();
                for volt in &volts {
                    let activation = volt.activation.as_ref();
                    let named = activation.and_then(|it| it.language.as_ref());
                    known.extend(named.into_iter().flatten().cloned());
                }
                for language in running.open_languages() {
                    self.tell_without_plugin(language);
                }
                for volt in volts {
                    let id = volt.id();
                    if !self.stopped.contains(&id) {
                        self.unactivated_volts.insert(id, volt);
                    }
                }
                self.check_unactivated_volts(running);
            }
            InstallVolt(volt) => {
                tracing::debug!("InstallVolt {:?}", volt);
                let volt_id = volt.id();
                if self.removed.remove(&volt_id) {
                    self.stopped.remove(&volt_id);
                }
                self.installs += 1;
                let install = self.installs;
                self.installing.insert(volt_id, install);
                let plugin_rpc = self.plugin_rpc.clone();
                thread::spawn(move || {
                    let fetched =
                        FetchedVolt::fetch(&volt, &plugin_rpc.servers.environment);
                    plugin_rpc.tell(VoltFetched(volt, install, fetched));
                });
            }
            VoltFetched(volt, install, fetched) => {
                let volt_id = volt.id();
                // It was uninstalled since, or is being installed once more.
                if self.installing.get(&volt_id) != Some(&install) {
                    return;
                }
                let fetched = match fetched {
                    Ok(fetched) => fetched,
                    Err(err) => {
                        self.installing.remove(&volt_id);
                        self.tell_not_installed(volt, &err);
                        return;
                    }
                };
                self.unactivated_volts.remove(&volt_id);
                self.end_active(&volt_id, running);
                let plugin_rpc = self.plugin_rpc.clone();
                thread::spawn(move || {
                    let _alone = CHANGES_PLUGINS.lock();
                    let in_place = fetched.put_in_place();
                    plugin_rpc.tell(VoltInPlace(volt, install, in_place));
                });
            }
            VoltInPlace(volt, install, in_place) => {
                let volt_id = volt.id();
                let current = self.installing.get(&volt_id).copied();
                if current == Some(install) {
                    self.installing.remove(&volt_id);
                }
                let is_off = self.stopped.contains(&volt_id);
                match in_place {
                    // It was uninstalled while it was put there.
                    Ok(meta) if current.is_none() => {
                        self.handle_notification(RemoveVolt(meta), running);
                    }
                    Ok(meta) => {
                        let installed =
                            News::Installed(meta.clone(), volt_icon(&meta));
                        self.plugin_rpc.news.send(&installed);
                        if !is_off {
                            self.start(meta);
                        }
                    }
                    Err(err) => {
                        self.tell_not_installed(volt.clone(), &err);
                        // The version from before, if there is one. Without a folder of
                        // plugins there is none, and `err` has told of it.
                        let id = volt_id.to_string();
                        let is_there = Directory::plugins_directory()
                            .is_ok_and(|plugins| plugins.join(id).exists());
                        if is_there && !is_off {
                            self.handle_notification(EnableVolt(volt), running);
                        }
                    }
                }
            }
            InstallDropped(volt) => {
                // One that was asked for since goes on.
                if !self.installing.contains_key(&volt.id()) {
                    self.tell_not_installed(
                        volt,
                        &anyhow::anyhow!("it was being uninstalled"),
                    );
                }
            }
            ReloadVolt(volt) => {
                tracing::debug!("ReloadVolt {:?}", volt);
                let volt_id = volt.id();
                self.stop_volt(&volt_id, running);
                self.stopped.remove(&volt_id);
                if let Err(err) = self.plugin_rpc.unactivated_volts(vec![volt]) {
                    tracing::error!("{:?}", err);
                }
            }
            StopVolt(volt) => {
                tracing::debug!("StopVolt {:?}", volt);
                self.stop_volt(&volt.id(), running);
            }
            RemoveVolt(volt) => {
                tracing::debug!("RemoveVolt {:?}", volt);
                match installed_folder(&volt) {
                    Ok(installed) => {
                        self.stop_volt(&volt.id(), running);
                        self.removed.insert(volt.id());
                        let dropped = self.installing.remove(&volt.id()).is_some();
                        let plugin_rpc = self.plugin_rpc.clone();
                        thread::spawn(move || {
                            if !remove_volt(&plugin_rpc, &volt, installed) && dropped
                            {
                                plugin_rpc.tell(InstallDropped(volt.info()));
                            }
                        });
                    }
                    Err(err) => {
                        let sayer = &self.plugin_rpc.servers.sayer;
                        tell_not_uninstalled(sayer, &volt, &err);
                    }
                }
            }
            EnableVolt(volt) => {
                tracing::debug!("EnableVolt {:?}", volt);
                let volt_id = volt.id();
                self.stopped.remove(&volt_id);
                if running.has(&volt_id) {
                    return;
                }
                let plugin_rpc = self.plugin_rpc.clone();
                let extra_plugin_paths = self.extra_plugin_paths.clone();
                thread::spawn(move || {
                    let sayer = plugin_rpc.servers.sayer.clone();
                    let name = volt.display_name.clone();
                    let handed = find_volt(&extra_plugin_paths, &volt)
                        .and_then(|meta| plugin_rpc.unactivated_volts(vec![meta]));
                    if let Err(err) = handed {
                        tell_not_started(&sayer, &name, &err);
                    }
                });
            }
        }
    }
}

impl Plugins for PluginCatalog {
    fn file_opened(&mut self, language: &str, running: &mut Running) {
        self.check_unactivated_volts(running);
        self.look_for_idle(running);
        self.tell_without_plugin(language);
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
        self.give_back(&volts, running);
        self.check_unactivated_volts(running);
    }

    fn is_wanted(&self, id: &VoltID) -> bool {
        // It can have been given back while it started.
        !self.stopped.contains(id) && !self.unactivated_volts.contains_key(id)
    }

    fn name_of(&self, id: &VoltID) -> Option<String> {
        self.active.get(id).map(|volt| volt.display_name.clone())
    }

    fn hear(&mut self, running: &mut Running) {
        while let Ok(notification) = self.messages.try_recv() {
            self.handle_notification(notification, running);
        }
    }
}
