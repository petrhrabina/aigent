use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use floem_rope::Rope;
use lsp_types::{
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, MessageType,
    SemanticTokens, ShowMessageParams, TextDocumentIdentifier, TextDocumentItem,
    notification::{DidCloseTextDocument, DidOpenTextDocument},
};
use paths::Directory;
use psp_types::Notification;
use rpc::{
    RequestId, RpcError,
    dap_types::{self, DapId, DapServer, SetBreakpointsResponse},
    plugin::{PluginId, VoltID, VoltInfo, VoltMetadata},
    proxy::Abilities,
    style::LineStyle,
};
use serde_json::Value;

use super::{
    PluginCatalogNotification, PluginCatalogRpcHandler, abilities,
    dap::{DapClient, DapRpcHandler, DebuggerData},
    document_change::DocumentChange,
    psp::{
        CloneableCallback, PluginServerRpc, PluginServerRpcHandler, ResponseHandler,
        RpcCallback,
    },
    volt_icon,
    wasi::{load_all_volts, reason, start_or_tell, tell_not_started},
};
use crate::{
    CHANGES_PLUGINS, FetchedVolt, installed_folder,
    psp::{PluginHandlerNotification, STOPPED_EARLY},
    remove_volt, tell_not_uninstalled,
    wasi::enable_volt,
};

pub struct PluginCatalog {
    pub workspace: Option<PathBuf>,
    pub plugin_rpc: PluginCatalogRpcHandler,
    pub plugins: HashMap<PluginId, PluginServerRpcHandler>,
    pub daps: HashMap<DapId, DapRpcHandler>,
    pub debuggers: HashMap<String, DebuggerData>,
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
    /// The plugins that were ended. One can still have a server on its way to start.
    pub ended: HashSet<PluginId>,
    pub open_files: HashMap<PathBuf, OpenFile>,
    /// The volts for workspaces with files that this one did not have.
    pub without_files: HashSet<VoltID>,
    /// The languages that the installed volts name, `None` until those are read.
    pub known_languages: Option<HashSet<String>>,
    pub extra_plugin_paths: Vec<PathBuf>,
}

/// See [`PluginCatalog::rest`]. In milliseconds, a test makes it shorter.
pub(crate) static REST: AtomicU64 = AtomicU64::new(2 * 60 * 1000);

/// An open document as the servers have been told of it. One that starts later is given this.
pub struct OpenFile {
    language_id: String,
    version: i32,
    text: Rope,
}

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
    pub fn new(
        workspace: Option<PathBuf>,
        disabled_volts: Vec<VoltID>,
        extra_plugin_paths: Vec<PathBuf>,
        plugin_configurations: HashMap<String, HashMap<String, serde_json::Value>>,
        plugin_rpc: PluginCatalogRpcHandler,
    ) -> Self {
        let plugin = Self {
            workspace,
            plugin_rpc: plugin_rpc.clone(),
            plugin_configurations,
            plugins: HashMap::new(),
            daps: HashMap::new(),
            debuggers: HashMap::new(),
            unactivated_volts: HashMap::new(),
            active: HashMap::new(),
            idle: HashMap::new(),
            rest: Duration::from_millis(REST.load(Ordering::Relaxed)),
            stopped: disabled_volts.iter().cloned().collect(),
            removed: HashSet::new(),
            installing: HashMap::new(),
            installs: 0,
            ended: HashSet::new(),
            open_files: HashMap::new(),
            without_files: HashSet::new(),
            known_languages: None,
            extra_plugin_paths: extra_plugin_paths.clone(),
        };

        thread::spawn(move || {
            load_all_volts(&plugin_rpc, &extra_plugin_paths, &disabled_volts);
        });

        plugin
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    pub(crate) fn handle_server_request(
        &mut self,
        plugin_id: Option<PluginId>,
        request_sent: Option<Arc<AtomicUsize>>,
        asked_by: Option<RequestId>,
        method: Cow<'static, str>,
        params: Value,
        language_id: Option<String>,
        path: Option<PathBuf>,
        check: bool,
        f: Box<dyn CloneableCallback<Value, RpcError>>,
    ) {
        if let Some(plugin_id) = plugin_id {
            if let Some(plugin) = self.plugins.get(&plugin_id) {
                plugin.server_request_common(
                    method,
                    params,
                    language_id,
                    path,
                    check,
                    asked_by,
                    ResponseHandler::Callback(Box::new(move |result| {
                        f(plugin_id, result);
                    })),
                );
            } else {
                f(
                    plugin_id,
                    Err(RpcError {
                        code: 0,
                        message: "plugin doesn't exist".to_string(),
                    }),
                );
            }
            return;
        }

        if let Some(request_sent) = request_sent {
            // if there are no plugins installed the callback of the client is not called
            // so check if plugins list is empty
            if self.plugins.is_empty() {
                // Add a request
                request_sent.fetch_add(1, Ordering::Relaxed);

                // make a direct callback with an "error"
                f(
                    rpc::plugin::PluginId(0),
                    Err(RpcError {
                        code: 0,
                        message: RpcError::NO_PLUGIN.to_string(),
                    }),
                );
                return;
            }
            request_sent.fetch_add(self.plugins.len(), Ordering::Relaxed);
        }
        for (plugin_id, plugin) in &self.plugins {
            let f = dyn_clone::clone_box(&*f);
            let plugin_id = *plugin_id;
            plugin.server_request_common(
                method.clone(),
                params.clone(),
                language_id.clone(),
                path.clone(),
                check,
                asked_by,
                ResponseHandler::Callback(Box::new(move |result| {
                    f(plugin_id, result);
                })),
            );
        }
    }

    pub(crate) fn handle_server_notification(
        &mut self,
        plugin_id: Option<PluginId>,
        method: impl Into<Cow<'static, str>>,
        params: Value,
        language_id: Option<String>,
        path: Option<PathBuf>,
        check: bool,
    ) {
        if let Some(plugin_id) = plugin_id {
            if let Some(plugin) = self.plugins.get(&plugin_id) {
                plugin.server_notification(method, params, language_id, path, check);
            }

            return;
        }

        // Otherwise send it to all plugins
        let method = method.into();
        for plugin in self.plugins.values() {
            plugin.server_notification(
                method.clone(),
                params.clone(),
                language_id.clone(),
                path.clone(),
                check,
            );
        }
    }

    /// Tells the servers that nobody waits for the answer to a request of the app.
    pub(crate) fn cancel(&self, asked_by: RequestId) {
        for plugin in self.plugins.values() {
            plugin.handle_rpc(PluginServerRpc::Cancel(asked_by));
        }
    }

    /// What the servers of the file can be asked for.
    pub(crate) fn abilities_for(&self, language_id: &str, path: &Path) -> Abilities {
        let servers = self.plugins.values();
        servers
            .filter_map(|it| it.abilities_for(language_id, path))
            .fold(Abilities::default(), abilities::both)
    }

    /// Ends `volt_id`, whatever it has got to, and lets it start no more until it is let again.
    fn stop_volt(&mut self, volt_id: &VoltID) {
        self.stopped.insert(volt_id.clone());
        self.unactivated_volts.remove(volt_id);
        self.end_active(volt_id);
    }

    /// Ends what runs of `volt_id` and gives back what it was started from.
    fn end_active(&mut self, volt_id: &VoltID) -> Option<VoltMetadata> {
        self.end_plugins(volt_id, None);
        self.idle.remove(volt_id);
        self.active.remove(volt_id)
    }

    /// Ends the volts, which start again with the next file that needs them.
    fn give_back(&mut self, volts: &[VoltID]) {
        for id in volts {
            if let Some(meta) = self.end_active(id) {
                self.unactivated_volts.insert(id.clone(), meta);
            }
        }
    }

    /// Notes which volts no open file needs any more.
    fn look_for_idle(&mut self) {
        let end = Instant::now() + self.rest;
        for (id, meta) in &self.active {
            let activation = meta.activation.as_ref();
            let is_needed = match activation.and_then(|it| it.language.as_ref()) {
                Some(named) if !named.is_empty() => {
                    let mut open = self.open_files.values();
                    open.any(|open| named.contains(&open.language_id))
                }
                _ => !self.open_files.is_empty(),
            };
            if is_needed {
                self.idle.remove(id);
            } else {
                self.idle.entry(id.clone()).or_insert(end);
            }
        }
    }

    /// When [`Self::end_idle`] has something to do, if nothing happens until then.
    pub(crate) fn next_end(&self) -> Option<Instant> {
        self.idle.values().min().copied()
    }

    /// Ends the volts whose time has come.
    pub(crate) fn end_idle(&mut self) {
        let now = Instant::now();
        let ended = self.idle.iter().filter(|(_, end)| **end <= now);
        let ended: Vec<_> = ended.map(|(id, _)| id.clone()).collect();
        for id in &ended {
            tracing::debug!("{id} ends, no open file needs it");
        }
        self.give_back(&ended);
    }

    /// Ends what runs of `volt_id`, the plugin and the servers it has started, but not the servers
    /// that `but_by` has started.
    fn end_plugins(&mut self, volt_id: &VoltID, but_by: Option<PluginId>) {
        let of_volt = |_: &PluginId, plugin: &mut PluginServerRpcHandler| {
            plugin.volt_id == *volt_id
                && (but_by.is_none() || plugin.spawned_by != but_by)
        };
        let plugins: Vec<_> = self.plugins.extract_if(of_volt).collect();
        // Ending the plugin can end a server it has started before that server's turn comes.
        for (_, plugin) in &plugins {
            plugin.stop_is_asked();
        }
        for (_, plugin) in plugins {
            self.end(&plugin);
        }
    }

    fn end(&mut self, plugin: &PluginServerRpcHandler) {
        self.ended.insert(plugin.plugin_id);
        plugin.shutdown();
        self.plugin_rpc.given.lock().take_back(plugin.plugin_id);
        self.plugin_rpc.core_rpc.servers_changed();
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
        tracing::debug!("{:?} {:?}", meta.id(), configurations);
        let plugin_rpc = self.plugin_rpc.clone();
        thread::spawn(move || {
            start_or_tell(workspace, configurations, &plugin_rpc, &meta);
        });
    }

    fn tell_not_installed(&self, volt: VoltInfo, err: &anyhow::Error) {
        // The user is told with the plugin. A failure to download is of the network or the server.
        tracing::warn!("{} is not installed: {err:?}", volt.id());
        self.plugin_rpc.core_rpc.volt_installing(volt, reason(err));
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
            self.plugin_rpc.core_rpc.log(
                rpc::core::LogLevel::Warn,
                format!(
                    "no plugin for {language_id} is installed, so its files have no \
                     completion, no definitions and no errors"
                ),
                Some("plugin_host::catalog".to_string()),
            );
        }
    }

    /// Starts the volts that have something to do now. None has before a document is open.
    fn check_unactivated_volts(&mut self) {
        if self.open_files.is_empty() {
            return;
        }
        let needed: Vec<VoltID> = self
            .unactivated_volts
            .iter()
            .filter(|(id, meta)| {
                let Some(activation) = &meta.activation else {
                    return false;
                };
                let mut open = self.open_files.values();
                match &activation.language {
                    // What it is for is known, so what the workspace has says nothing more.
                    Some(named) if !named.is_empty() => {
                        open.any(|open| named.contains(&open.language_id))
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

    pub(crate) fn handle_did_open_text_document(
        &mut self,
        document: &TextDocumentItem,
    ) {
        match document.uri.to_file_path() {
            Ok(path) => {
                let open = OpenFile {
                    language_id: document.language_id.clone(),
                    version: document.version,
                    text: Rope::from(document.text.as_str()),
                };
                self.open_files.insert(path, open);
            }
            // The error carries nothing.
            Err(()) => {
                tracing::error!(
                    "the document {} was opened, which is not a file of this \
                     computer: it activates no plugin",
                    document.uri
                );
            }
        }
        self.check_unactivated_volts();
        self.look_for_idle();
        self.tell_without_plugin(&document.language_id);

        let path = document.uri.to_file_path().ok();
        for plugin in self.plugins.values() {
            plugin.server_notification(
                DidOpenTextDocument::METHOD,
                DidOpenTextDocumentParams {
                    text_document: document.clone(),
                },
                Some(document.language_id.clone()),
                path.clone(),
                true,
            );
        }
    }

    pub(crate) fn handle_did_close_text_document(
        &mut self,
        language_id: &str,
        document: &TextDocumentIdentifier,
    ) {
        let path = document.uri.to_file_path().ok();
        if let Some(path) = &path {
            self.open_files.remove(path);
        }
        for plugin in self.plugins.values() {
            plugin.server_notification(
                DidCloseTextDocument::METHOD,
                DidCloseTextDocumentParams {
                    text_document: document.clone(),
                },
                Some(language_id.to_string()),
                path.clone(),
                true,
            );
        }
        self.look_for_idle();
    }

    pub fn handle_did_save_text_document(
        &mut self,
        language_id: &str,
        path: &Path,
        text_document: &TextDocumentIdentifier,
        text: &Rope,
    ) {
        for plugin in self.plugins.values() {
            plugin.handle_rpc(PluginServerRpc::DidSaveTextDocument {
                language_id: language_id.to_string(),
                path: path.to_path_buf(),
                text_document: text_document.clone(),
                text: text.clone(),
            });
        }
    }

    pub(crate) fn handle_did_change_text_document(
        &mut self,
        change: DocumentChange,
    ) {
        let path = change.document.uri.to_file_path().ok();
        if let Some(open) = path.and_then(|path| self.open_files.get_mut(&path)) {
            open.version = change.document.version;
            open.text = change.after.clone();
        }
        let change = Arc::new(change);
        for plugin in self.plugins.values() {
            plugin
                .handle_rpc(PluginServerRpc::DidChangeTextDocument(change.clone()));
        }
    }

    pub fn format_semantic_tokens(
        &self,
        plugin_id: PluginId,
        tokens: SemanticTokens,
        text: Rope,
        f: Box<dyn RpcCallback<Vec<LineStyle>, RpcError>>,
    ) {
        if let Some(plugin) = self.plugins.get(&plugin_id) {
            plugin.handle_rpc(PluginServerRpc::FormatSemanticTokens {
                tokens,
                text,
                f,
            });
        } else {
            f.call(Err(RpcError {
                code: 0,
                message: "plugin doesn't exist".to_string(),
            }));
        }
    }

    pub fn dap_variable(
        &self,
        dap_id: DapId,
        reference: usize,
        f: Box<dyn RpcCallback<Vec<dap_types::Variable>, RpcError>>,
    ) {
        if let Some(dap) = self.daps.get(&dap_id) {
            dap.variables_async(
                reference,
                |result: Result<dap_types::VariablesResponse, RpcError>| {
                    f.call(result.map(|resp| resp.variables));
                },
            );
        } else {
            f.call(Err(RpcError {
                code: 0,
                message: "plugin doesn't exist".to_string(),
            }));
        }
    }

    pub fn dap_get_scopes(
        &self,
        dap_id: DapId,
        frame_id: usize,
        f: Box<
            dyn RpcCallback<
                    Vec<(dap_types::Scope, Vec<dap_types::Variable>)>,
                    RpcError,
                >,
        >,
    ) {
        if let Some(dap) = self.daps.get(&dap_id) {
            let local_dap = dap.clone();
            dap.scopes_async(
                frame_id,
                move |result: Result<dap_types::ScopesResponse, RpcError>| {
                    match result {
                        Ok(resp) => {
                            let scopes = resp.scopes.clone();
                            if let Some(scope) = resp.scopes.first() {
                                let scope = scope.to_owned();
                                thread::spawn(move || {
                                    local_dap.variables_async(
                                        scope.variables_reference,
                                        move |result: Result<
                                            dap_types::VariablesResponse,
                                            RpcError,
                                        >| {
                                            if let Err(err) = &result {
                                                tracing::warn!(
                                                    "the dap server gave no \
                                                     variables of a scope: {err:?}"
                                                );
                                            }
                                            let resp: Vec<(
                                                dap_types::Scope,
                                                Vec<dap_types::Variable>,
                                            )> = scopes
                                                .iter()
                                                .enumerate()
                                                .map(|(index, s)| {
                                                    (
                                                        s.clone(),
                                                        if index == 0 {
                                                            result
                                                                .as_ref()
                                                                .map_or_default(|resp| {
                                                                    resp.variables
                                                                        .clone()
                                                                })
                                                        } else {
                                                            Vec::new()
                                                        },
                                                    )
                                                })
                                                .collect();
                                            f.call(Ok(resp));
                                        },
                                    );
                                });
                            } else {
                                f.call(Ok(Vec::new()));
                            }
                        }
                        Err(e) => {
                            f.call(Err(e));
                        }
                    }
                },
            );
        } else {
            f.call(Err(RpcError {
                code: 0,
                message: "plugin doesn't exist".to_string(),
            }));
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each message, and all it does is to pass it on"
    )]
    pub fn handle_notification(&mut self, notification: PluginCatalogNotification) {
        use PluginCatalogNotification::{
            DapContinue, DapDisconnect, DapDisconnected, DapLoaded, DapPause,
            DapProcessId, DapRestart, DapSetBreakpoints, DapStart, DapStepInto,
            DapStepOut, DapStepOver, DapStop, EnableVolt, InstallDropped,
            InstallVolt, PluginServerLoaded, RegisterDebuggerType, ReloadVolt,
            RemoveVolt, RestartServers, ServerStopped, Shutdown, StopVolt,
            UnactivatedVolts, UpdatePluginConfigs, VoltFetched, VoltInPlace,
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
                for open in self.open_files.values() {
                    self.tell_without_plugin(&open.language_id);
                }
                for volt in volts {
                    let id = volt.id();
                    if !self.stopped.contains(&id) {
                        self.unactivated_volts.insert(id, volt);
                    }
                }
                self.check_unactivated_volts();
            }
            UpdatePluginConfigs(configs) => {
                tracing::debug!("UpdatePluginConfigs {:?}", configs);
                self.plugin_configurations = configs;
            }
            PluginServerLoaded(plugin) => {
                let is_ended = match plugin.spawned_by {
                    Some(spawned_by) => self.ended.contains(&spawned_by),
                    // It can have been given back while it started.
                    None => {
                        self.stopped.contains(&plugin.volt_id)
                            || self.unactivated_volts.contains_key(&plugin.volt_id)
                    }
                };
                if is_ended || self.ended.contains(&plugin.plugin_id) {
                    let spawner =
                        plugin.spawned_by.and_then(|id| self.plugins.get(&id));
                    if let Some(spawner) = spawner {
                        spawner.handle_rpc(PluginServerRpc::Handler(
                            PluginHandlerNotification::SpawnedPluginFailed {
                                plugin_id: plugin.plugin_id,
                                why: STOPPED_EARLY.to_string(),
                            },
                        ));
                    }
                    self.end(&plugin);
                    return;
                }
                if plugin.spawned_by.is_none() {
                    // Turned off and on while it started, it comes twice. A server of its own can
                    // have come before it.
                    self.end_plugins(&plugin.volt_id, Some(plugin.plugin_id));
                }

                // The texts are those the queue has come to. The proxy can be further, and the changes in
                // between would come to this server once more.
                for (path, open) in &self.open_files {
                    let Some(uri) = crate::file_uri(path) else {
                        continue;
                    };
                    plugin.server_notification(
                        DidOpenTextDocument::METHOD,
                        DidOpenTextDocumentParams {
                            text_document: TextDocumentItem {
                                uri,
                                language_id: open.language_id.clone(),
                                version: open.version,
                                text: open.text.to_string(),
                            },
                        },
                        Some(open.language_id.clone()),
                        Some(path.clone()),
                        true,
                    );
                }

                let plugin_id = plugin.plugin_id;
                let spawned_by = plugin.spawned_by;
                self.look_for_idle();

                self.plugins.insert(plugin.plugin_id, plugin);
                self.plugin_rpc.core_rpc.servers_changed();

                if let Some(spawned_by) = spawned_by
                    && let Some(plugin) = self.plugins.get(&spawned_by)
                {
                    plugin.handle_rpc(PluginServerRpc::Handler(
                        PluginHandlerNotification::SpawnedPluginLoaded { plugin_id },
                    ));
                }
            }
            ServerStopped(server) => match self.plugins.remove(&server) {
                Some(server) => {
                    if !server.stop_was_asked() {
                        let volt = self.active.get(&server.volt_id);
                        let name = volt.map_or_else(
                            || server.volt_id.name.clone(),
                            |volt| volt.display_name.clone(),
                        );
                        let why = "It has stopped by itself".to_string();
                        self.plugin_rpc.core_rpc.server_failed(name, why);
                    }
                    self.end(&server);
                }
                None => {
                    // It can have died before the word that it runs is here.
                    self.ended.insert(server);
                }
            },
            RestartServers => {
                let volts: Vec<_> = self.active.keys().cloned().collect();
                self.give_back(&volts);
                self.check_unactivated_volts();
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
                    let fetched = FetchedVolt::fetch(&volt, &plugin_rpc.environment);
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
                self.end_active(&volt_id);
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
                        self.handle_notification(RemoveVolt(meta));
                    }
                    Ok(meta) => {
                        let core_rpc = &self.plugin_rpc.core_rpc;
                        core_rpc.volt_installed(meta.clone(), volt_icon(&meta));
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
                            self.handle_notification(EnableVolt(volt));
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
                self.stop_volt(&volt_id);
                self.stopped.remove(&volt_id);
                if let Err(err) = self.plugin_rpc.unactivated_volts(vec![volt]) {
                    tracing::error!("{:?}", err);
                }
            }
            StopVolt(volt) => {
                tracing::debug!("StopVolt {:?}", volt);
                self.stop_volt(&volt.id());
            }
            RemoveVolt(volt) => {
                tracing::debug!("RemoveVolt {:?}", volt);
                let core_rpc = self.plugin_rpc.core_rpc.clone();
                match installed_folder(&volt) {
                    Ok(installed) => {
                        self.stop_volt(&volt.id());
                        self.removed.insert(volt.id());
                        let dropped = self.installing.remove(&volt.id()).is_some();
                        let plugin_rpc = self.plugin_rpc.clone();
                        thread::spawn(move || {
                            if !remove_volt(&core_rpc, &volt, installed) && dropped {
                                plugin_rpc.tell(InstallDropped(volt.info()));
                            }
                        });
                    }
                    Err(err) => tell_not_uninstalled(&core_rpc, &volt, &err),
                }
            }
            EnableVolt(volt) => {
                tracing::debug!("EnableVolt {:?}", volt);
                let volt_id = volt.id();
                self.stopped.remove(&volt_id);
                for volt in self.plugins.values() {
                    if volt.volt_id == volt_id {
                        return;
                    }
                }
                let plugin_rpc = self.plugin_rpc.clone();
                let extra_plugin_paths = self.extra_plugin_paths.clone();
                thread::spawn(move || {
                    let core_rpc = plugin_rpc.core_rpc.clone();
                    let name = volt.display_name.clone();
                    if let Err(err) =
                        enable_volt(&plugin_rpc, &extra_plugin_paths, &volt)
                    {
                        tell_not_started(&core_rpc, &name, &err);
                    }
                });
            }
            DapLoaded(dap_rpc) => {
                self.daps.insert(dap_rpc.dap_id, dap_rpc);
            }
            DapDisconnected(dap_id) => {
                self.daps.remove(&dap_id);
            }
            DapStart {
                config,
                breakpoints,
            } => {
                let workspace = self.workspace.clone();
                let plugin_rpc = self.plugin_rpc.clone();
                if let Some(debugger) = config
                    .ty
                    .as_ref()
                    .and_then(|ty| self.debuggers.get(ty).cloned())
                {
                    thread::spawn(move || {
                        match DapClient::start(
                            DapServer {
                                program: debugger.program,
                                args: debugger.args.unwrap_or_default(),
                                cwd: workspace,
                            },
                            config.clone(),
                            breakpoints,
                            plugin_rpc.clone(),
                        ) {
                            Ok(dap_rpc) => {
                                if let Err(err) =
                                    plugin_rpc.dap_loaded(dap_rpc.clone())
                                {
                                    // The catalog has ended, as it does when Lapce
                                    // closes.
                                    tracing::debug!(
                                        "a debug adapter started after the plugin \
                                         catalog ended: {err:#}"
                                    );
                                }

                                if let Err(err) = dap_rpc.launch(&config) {
                                    tracing::error!(
                                        "the debug adapter did not launch {:?}: \
                                         {err:#}",
                                        config.program
                                    );
                                }
                            }
                            Err(err) => {
                                tracing::error!(
                                    "the debug adapter for {:?} did not start: \
                                     {err:#}",
                                    config.program
                                );
                            }
                        }
                    });
                } else {
                    self.plugin_rpc.core_rpc.show_message(
                        "debug fail".to_owned(),
                        ShowMessageParams {
                            typ: MessageType::ERROR,
                            message: "Debugger not found. Please install the appropriate plugin.".to_owned(),
                        },
                    );
                }
            }
            DapProcessId {
                dap_id,
                process_id,
                term_id,
            } => {
                if let Some(dap) = self.daps.get(&dap_id)
                    && let Err(err) =
                        dap.termain_process_tx.send((term_id, process_id))
                {
                    tracing::error!("{:?}", err);
                }
            }
            DapContinue { dap_id, thread_id } => {
                if let Some(dap) = self.daps.get(&dap_id).cloned() {
                    let plugin_rpc = self.plugin_rpc.clone();
                    thread::spawn(move || match dap.continue_thread(thread_id) {
                        Ok(_) => plugin_rpc.core_rpc.dap_continued(dap_id),
                        Err(err) => tracing::warn!(
                            "the debug adapter did not continue the thread \
                                 {thread_id}: {err:#}"
                        ),
                    });
                }
            }
            DapPause { dap_id, thread_id } => {
                if let Some(dap) = self.daps.get(&dap_id).cloned() {
                    thread::spawn(move || {
                        if let Err(err) = dap.pause_thread(thread_id) {
                            tracing::warn!(
                                "the debug adapter did not pause the thread \
                                 {thread_id}: {err:#}"
                            );
                        }
                    });
                }
            }
            DapStepOver { dap_id, thread_id } => {
                if let Some(dap) = self.daps.get(&dap_id).cloned() {
                    dap.next(thread_id);
                }
            }
            DapStepInto { dap_id, thread_id } => {
                if let Some(dap) = self.daps.get(&dap_id).cloned() {
                    dap.step_in(thread_id);
                }
            }
            DapStepOut { dap_id, thread_id } => {
                if let Some(dap) = self.daps.get(&dap_id).cloned() {
                    dap.step_out(thread_id);
                }
            }
            DapStop { dap_id } => {
                if let Some(dap) = self.daps.get(&dap_id) {
                    dap.stop();
                }
            }
            DapDisconnect { dap_id } => {
                if let Some(dap) = self.daps.get(&dap_id).cloned() {
                    thread::spawn(move || {
                        if let Err(err) = dap.disconnect() {
                            tracing::warn!(
                                "the debug adapter did not disconnect: {err:#}"
                            );
                        }
                    });
                }
            }
            DapRestart {
                dap_id,
                breakpoints,
            } => {
                if let Some(dap) = self.daps.get(&dap_id) {
                    dap.restart(breakpoints);
                }
            }
            DapSetBreakpoints {
                dap_id,
                path,
                breakpoints,
            } => {
                if let Some(dap) = self.daps.get(&dap_id) {
                    let core_rpc = self.plugin_rpc.core_rpc.clone();
                    dap.set_breakpoints_async(
                        path.clone(),
                        breakpoints,
                        move |result: Result<SetBreakpointsResponse, RpcError>| {
                            match result {
                                Ok(resp) => {
                                    core_rpc.dap_breakpoints_resp(
                                        dap_id,
                                        path,
                                        resp.breakpoints.unwrap_or_default(),
                                    );
                                }
                                Err(err) => {
                                    tracing::warn!(
                                        "the debug adapter did not set the \
                                         breakpoints: {err:?}"
                                    );
                                }
                            }
                        },
                    );
                }
            }
            RegisterDebuggerType {
                debugger_type,
                program,
                args,
            } => {
                self.debuggers.insert(
                    debugger_type.clone(),
                    DebuggerData {
                        debugger_type,
                        program,
                        args,
                    },
                );
            }
            Shutdown => {
                for (_, plugin) in std::mem::take(&mut self.plugins) {
                    self.end(&plugin);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use floem_rope::RopeDelta;
    use lsp_types::{Url, VersionedTextDocumentIdentifier};
    use process::Environment;
    use rpc::{core::CoreRpcHandler, proxy::ProxyRpcHandler};

    use super::*;

    /// Told of each change after that, it has the text of the editor. The proxy, which is ahead of
    /// the queue of the catalog, would give a later text and the change would come twice.
    #[test]
    fn a_server_that_starts_late_gets_the_text_its_first_change_follows() {
        let (core_rpc, proxy_rpc) = (CoreRpcHandler::new(), ProxyRpcHandler::new());
        let folder = tempfile::tempdir().unwrap();
        paths::Directory::set_home(folder.path()).unwrap();
        let mut catalog = PluginCatalog::new(
            None,
            Vec::new(),
            Vec::new(),
            HashMap::new(),
            PluginCatalogRpcHandler::new(
                core_rpc,
                proxy_rpc,
                Environment::inherited(),
            ),
        );
        let uri = Url::parse("file:///a.rs").unwrap();
        let change = |version: i32, before: &str, after: &str| {
            let added = Rope::from(&after[before.len()..]);
            let delta = RopeDelta::simple_edit(before.len().., added, before.len());
            let document =
                VersionedTextDocumentIdentifier::new(uri.clone(), version);
            let (before, after) = (Rope::from(before), Rope::from(after));
            DocumentChange::new("rust".into(), document, vec![delta], before, after)
        };
        catalog.handle_did_open_text_document(&TextDocumentItem {
            uri: uri.clone(),
            language_id: "rust".into(),
            version: 1,
            text: "a".into(),
        });
        catalog.handle_did_change_text_document(change(2, "a", "ab"));

        let volt = VoltID {
            author: "test".into(),
            name: "volt".into(),
        };
        let (io_tx, _io_rx) = crossbeam_channel::unbounded();
        let server = PluginServerRpcHandler::new(volt, None, None, io_tx);
        let loaded = PluginCatalogNotification::PluginServerLoaded(server.clone());
        catalog.handle_notification(loaded);
        catalog.handle_did_change_text_document(change(3, "ab", "abc"));

        let told: Vec<_> = server
            .queued()
            .into_iter()
            .filter_map(|rpc| match rpc {
                PluginServerRpc::ServerNotification { params, .. } => {
                    let params = serde_json::to_value(params).unwrap();
                    let document = &params["textDocument"];
                    let (version, text) = (&document["version"], &document["text"]);
                    Some(format!("open {version} {text}"))
                }
                PluginServerRpc::DidChangeTextDocument(change) => {
                    let part = &change.parts()[0];
                    let version = change.document.version;
                    Some(format!("change {version} {:?}", part.text))
                }
                // Every server is asked to initialize first.
                _ => None,
            })
            .collect();
        assert_eq!(told, [r#"open 2 "ab""#, r#"change 3 "c""#]);
    }
}
