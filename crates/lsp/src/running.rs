//! The language servers that run for one folder, with the plugins that are servers themselves. They are
//! told of the open files and asked about them, all on one thread. Which of them run says
//! [`Plugins`](crate::Plugins).

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use crate::{
    answers::{Abilities, Coloured},
    ids::{PluginId, RequestId, VoltID},
    refusal::RpcError,
};
use floem_rope::Rope;
use lsp_types::{
    DidOpenTextDocumentParams, SemanticTokens, TextDocumentIdentifier,
    TextDocumentItem,
    notification::{DidOpenTextDocument, Notification},
};
use serde_json::Value;

use crate::{
    abilities,
    document_change::DocumentChange,
    psp::{
        CloneableCallback, PluginServerRpc, PluginServerRpcHandler, ResponseHandler,
        RpcCallback,
    },
    requests::{ServersRpc, file_uri},
};

/// An open document as the servers have been told of it. One that starts later is given this.
pub(crate) struct OpenFile {
    /// A later opening of the same file has another one, and nothing of the earlier one is for it.
    pub(crate) id: u64,
    pub(crate) language_id: String,
    pub(crate) version: i32,
    pub(crate) text: Rope,
}

/// What runs for a folder, and the files that are open in it.
pub struct Running {
    pub(crate) rpc: ServersRpc,
    pub(crate) plugins: HashMap<PluginId, PluginServerRpcHandler>,
    /// Those of them that have not said yet what they can do. Until then they are told of no file.
    pub(crate) waiting: HashSet<PluginId>,
    /// The plugins that were ended. One can still have a server on its way to start.
    pub(crate) ended: HashSet<PluginId>,
    pub(crate) open_files: HashMap<PathBuf, OpenFile>,
}

impl Running {
    pub(crate) fn new(rpc: ServersRpc) -> Self {
        Self {
            rpc,
            plugins: HashMap::new(),
            waiting: HashSet::new(),
            ended: HashSet::new(),
            open_files: HashMap::new(),
        }
    }

    /// The languages of the open files, each file with its own.
    pub fn open_languages(&self) -> impl Iterator<Item = &String> {
        self.open_files.values().map(|open| &open.language_id)
    }

    /// Whether something of the plugin runs, itself or a server of it.
    #[must_use]
    pub fn has(&self, volt_id: &VoltID) -> bool {
        self.plugins.values().any(|it| it.volt_id == *volt_id)
    }

    /// Ends what runs of the plugin, itself and the servers it has started.
    pub fn end_all_of(&mut self, volt_id: &VoltID) {
        self.end_plugins(volt_id, None);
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
                    PluginId(0),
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

    /// Ends what runs of `volt_id`, the plugin and the servers it has started, but not the servers
    /// that `but_by` has started.
    pub(crate) fn end_plugins(
        &mut self,
        volt_id: &VoltID,
        but_by: Option<PluginId>,
    ) {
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

    pub(crate) fn end(&mut self, plugin: &PluginServerRpcHandler) {
        self.ended.insert(plugin.plugin_id);
        self.waiting.remove(&plugin.plugin_id);
        plugin.shutdown();
        self.rpc.take_back(plugin.plugin_id);
        self.rpc.sayer.servers_changed();
    }

    /// The plugins and servers that are told of the files. Another one is given all that is open once
    /// it has said what it can do.
    pub(crate) fn told_of_files(
        &self,
    ) -> impl Iterator<Item = &PluginServerRpcHandler> {
        let plugins = self.plugins.values();
        plugins.filter(|it| !self.waiting.contains(&it.plugin_id))
    }

    /// The texts are those the queue has come to. The documents can be further, and the changes in
    /// between would come to this server once more.
    pub(crate) fn tell_open_files(&self, plugin: &PluginServerRpcHandler) {
        for (path, open) in &self.open_files {
            let Some(uri) = file_uri(path) else {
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
    }

    /// Whether the file is open with this number, and not only by a later opening.
    fn is_open(&self, id: u64, path: &Path) -> bool {
        self.open_files.get(path).is_some_and(|it| it.id == id)
    }

    pub(crate) fn handle_did_save_text_document(
        &mut self,
        id: u64,
        language_id: &str,
        path: &Path,
        text_document: &TextDocumentIdentifier,
        text: &Rope,
    ) {
        if !self.is_open(id, path) {
            return;
        }
        for plugin in self.told_of_files() {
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
        id: u64,
        change: DocumentChange,
    ) {
        let path = change.document.uri.to_file_path().ok();
        let open = path.and_then(|path| self.open_files.get_mut(&path));
        let Some(open) = open.filter(|it| it.id == id) else {
            return;
        };
        open.version = change.document.version;
        open.text = change.after.clone();
        let change = Arc::new(change);
        for plugin in self.told_of_files() {
            plugin
                .handle_rpc(PluginServerRpc::DidChangeTextDocument(change.clone()));
        }
    }

    pub(crate) fn format_semantic_tokens(
        &self,
        plugin_id: PluginId,
        tokens: SemanticTokens,
        text: Rope,
        f: Box<dyn RpcCallback<Vec<Coloured>, RpcError>>,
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
}
