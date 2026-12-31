//! The servers of a folder with who gives them, on one thread.

use crossbeam_channel::RecvTimeoutError;
use floem_rope::Rope;
use lsp_types::{
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, TextDocumentIdentifier,
    TextDocumentItem,
    notification::{DidCloseTextDocument, DidOpenTextDocument, Notification},
};
#[cfg(any(test, feature = "test-support"))]
use {
    crate::psp::PluginServerRpcHandler, rpc::plugin::PluginId,
    std::collections::HashMap,
};

use crate::{
    client::start_or_tell,
    plugins::Plugins,
    psp::{PluginHandlerNotification, PluginServerRpc, STOPPED_EARLY},
    requests::{ServersMessage, ServersNotification, ServersRpc},
    running::{OpenFile, Running},
};
/// The servers of a folder and who gives them.
pub struct ServersOfFolder {
    pub(crate) running: Running,
    pub(crate) plugins: Box<dyn Plugins>,
}

impl ServersOfFolder {
    /// None runs yet.
    #[must_use]
    pub fn new(rpc: ServersRpc, plugins: Box<dyn Plugins>) -> Self {
        Self {
            running: Running::new(rpc),
            plugins,
        }
    }

    /// Handles what comes for the servers until nobody can send more.
    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each message, and all it does is to pass it on"
    )]
    pub(crate) fn mainloop(&mut self) {
        let messages = self.running.rpc.take_messages();
        loop {
            let msg = match self.plugins.next_end() {
                Some(end) => messages.recv_deadline(end),
                None => messages.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let msg = match msg {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => {
                    self.plugins.end_idle(&mut self.running);
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            match msg {
                ServersMessage::Start(server) => {
                    start_or_tell(self.running.rpc.clone(), *server);
                }
                ServersMessage::ServerRequest {
                    plugin_id,
                    request_sent,
                    asked_by,
                    method,
                    params,
                    language_id,
                    path,
                    check,
                    f,
                } => {
                    self.running.handle_server_request(
                        plugin_id,
                        request_sent,
                        asked_by,
                        method,
                        params,
                        language_id,
                        path,
                        check,
                        f,
                    );
                }
                ServersMessage::ServerNotification {
                    plugin_id,
                    method,
                    params,
                    language_id,
                    path,
                    check,
                } => {
                    self.running.handle_server_notification(
                        plugin_id,
                        method,
                        params,
                        language_id,
                        path,
                        check,
                    );
                }
                ServersMessage::Cancel(asked_by) => self.running.cancel(asked_by),
                ServersMessage::Abilities {
                    language_id,
                    path,
                    f,
                } => f.call(Ok(self.running.abilities_for(&language_id, &path))),
                ServersMessage::Handler(notification) => {
                    self.handle_notification(notification);
                }
                ServersMessage::FormatSemanticTokens {
                    plugin_id,
                    tokens,
                    text,
                    f,
                } => {
                    self.running
                        .format_semantic_tokens(plugin_id, tokens, text, f);
                }
                ServersMessage::DidOpenTextDocument { document } => {
                    self.handle_did_open_text_document(&document);
                }
                ServersMessage::DidCloseTextDocument {
                    language_id,
                    document,
                } => {
                    self.handle_did_close_text_document(&language_id, &document);
                }
                ServersMessage::DidSaveTextDocument {
                    language_id,
                    path,
                    text_document,
                    text,
                } => {
                    self.running.handle_did_save_text_document(
                        &language_id,
                        &path,
                        &text_document,
                        &text,
                    );
                }
                ServersMessage::DidChangeTextDocument(change) => {
                    self.running.handle_did_change_text_document(change);
                }
                ServersMessage::Shutdown => {
                    return;
                }
            }
        }
    }

    pub(crate) fn handle_did_open_text_document(
        &mut self,
        document: &TextDocumentItem,
    ) {
        let Self { running, plugins } = self;
        match document.uri.to_file_path() {
            Ok(path) => {
                let open = OpenFile {
                    language_id: document.language_id.clone(),
                    version: document.version,
                    text: Rope::from(document.text.as_str()),
                };
                running.open_files.insert(path, open);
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
        plugins.file_opened(&document.language_id, running);

        let path = document.uri.to_file_path().ok();
        for plugin in running.told_of_files() {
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
        let Self { running, plugins } = self;
        let path = document.uri.to_file_path().ok();
        if let Some(path) = &path {
            running.open_files.remove(path);
        }
        for plugin in running.told_of_files() {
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
        plugins.look_for_idle(running);
    }

    /// The plugins and servers that run, by their numbers.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn running(&self) -> HashMap<PluginId, PluginServerRpcHandler> {
        self.running.plugins.clone()
    }

    /// Does what has happened to the servers, or is to happen with them all.
    pub fn handle_notification(&mut self, notification: ServersNotification) {
        use ServersNotification::{
            PluginInitialized, PluginServerLoaded, PluginsWoken, RestartServers,
            ServerStopped, Shutdown,
        };
        let Self { running, plugins } = self;
        match notification {
            PluginServerLoaded(plugin) => {
                let is_ended = match plugin.spawned_by {
                    Some(spawned_by) => running.ended.contains(&spawned_by),
                    // It can have been given back while it started.
                    None => !plugins.is_wanted(&plugin.volt_id),
                };
                if is_ended || running.ended.contains(&plugin.plugin_id) {
                    let spawner =
                        plugin.spawned_by.and_then(|id| running.plugins.get(&id));
                    if let Some(spawner) = spawner {
                        spawner.handle_rpc(PluginServerRpc::Handler(
                            PluginHandlerNotification::SpawnedPluginFailed {
                                plugin_id: plugin.plugin_id,
                                why: STOPPED_EARLY.to_string(),
                            },
                        ));
                    }
                    running.end(&plugin);
                    return;
                }
                if plugin.spawned_by.is_none() {
                    // Turned off and on while it started, it comes twice. A server of its own can
                    // have come before it.
                    running.end_plugins(&plugin.volt_id, Some(plugin.plugin_id));
                }

                if plugin.is_initialized() {
                    running.tell_open_files(&plugin);
                } else {
                    running.waiting.insert(plugin.plugin_id);
                }

                let plugin_id = plugin.plugin_id;
                let spawned_by = plugin.spawned_by;
                plugins.look_for_idle(running);

                running.plugins.insert(plugin.plugin_id, plugin);
                running.rpc.core_rpc.servers_changed();

                if let Some(spawned_by) = spawned_by
                    && let Some(plugin) = running.plugins.get(&spawned_by)
                {
                    plugin.handle_rpc(PluginServerRpc::Handler(
                        PluginHandlerNotification::SpawnedPluginLoaded { plugin_id },
                    ));
                }
            }
            PluginInitialized(plugin) => {
                // One that was not waited for is told of the files when it comes, or has been.
                if running.waiting.remove(&plugin)
                    && let Some(plugin) = running.plugins.get(&plugin)
                {
                    running.tell_open_files(plugin);
                }
            }
            ServerStopped(server) => match running.plugins.remove(&server) {
                Some(server) => {
                    if !server.stop_was_asked() {
                        let name = plugins
                            .name_of(&server.volt_id)
                            .unwrap_or_else(|| server.volt_id.name.clone());
                        let why = "It has stopped by itself".to_string();
                        running.rpc.core_rpc.server_failed(name, why);
                    }
                    running.end(&server);
                }
                None => {
                    // It can have died before the word that it runs is here.
                    running.ended.insert(server);
                }
            },
            RestartServers => {
                plugins.restart(running);
            }
            PluginsWoken => plugins.hear(running),
            Shutdown => {
                for (_, plugin) in std::mem::take(&mut running.plugins) {
                    running.end(&plugin);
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
    use rpc::{core::CoreRpcHandler, plugin::VoltID};

    use super::*;
    use crate::{document_change::DocumentChange, plugins::Nobody};

    /// The servers of a folder without plugins, that a test gives its messages itself.
    struct Told {
        catalog: ServersOfFolder,
    }

    impl Told {
        fn new() -> Self {
            let rpc =
                ServersRpc::new(CoreRpcHandler::new(), Environment::inherited());
            let catalog = ServersOfFolder::new(rpc, Box::new(Nobody));
            Self { catalog }
        }

        fn uri() -> Url {
            Url::parse("file:///a.rs").unwrap()
        }

        fn open(&mut self, text: &str) {
            self.catalog
                .handle_did_open_text_document(&TextDocumentItem {
                    uri: Self::uri(),
                    language_id: "rust".into(),
                    version: 1,
                    text: text.into(),
                });
        }

        /// Writes at the end of the text.
        fn change(&mut self, version: i32, before: &str, after: &str) {
            let added = Rope::from(&after[before.len()..]);
            let delta = RopeDelta::simple_edit(before.len().., added, before.len());
            let document =
                VersionedTextDocumentIdentifier::new(Self::uri(), version);
            let (before, after) = (Rope::from(before), Rope::from(after));
            let change = DocumentChange::new(
                "rust".into(),
                document,
                vec![delta],
                before,
                after,
            );
            self.catalog.running.handle_did_change_text_document(change);
        }

        fn tell(&mut self, notification: ServersNotification) {
            self.catalog.handle_notification(notification);
        }
    }

    /// A plugin that has not said yet what it can do.
    fn server() -> PluginServerRpcHandler {
        let volt = VoltID {
            author: "test".into(),
            name: "volt".into(),
        };
        let (io_tx, _) = crossbeam_channel::unbounded();
        PluginServerRpcHandler::new(volt, None, None, io_tx)
    }

    /// What the server was told of the files since the last time.
    fn told(server: &PluginServerRpcHandler) -> Vec<String> {
        let queued = server.queued().into_iter();
        let told = queued.filter_map(|rpc| match rpc {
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
        });
        told.collect()
    }

    /// Told of each change after that, it has the text of the editor. The proxy, which is ahead of
    /// the queue of the catalog, would give a later text and the change would come twice.
    #[test]
    fn a_server_that_starts_late_gets_the_text_its_first_change_follows() {
        let mut catalog = Told::new();
        catalog.open("a");
        catalog.change(2, "a", "ab");
        let server = server();
        server.set_initialized();
        catalog.tell(ServersNotification::PluginServerLoaded(server.clone()));
        catalog.change(3, "ab", "abc");
        assert_eq!(told(&server), [r#"open 2 "ab""#, r#"change 3 "c""#]);
    }

    /// Before that nobody knows whether it wants to hear of them, and it would not.
    #[test]
    fn a_plugin_is_told_of_the_files_once_it_has_said_what_it_can_do() {
        let mut catalog = Told::new();
        catalog.open("a");
        let server = server();
        catalog.tell(ServersNotification::PluginServerLoaded(server.clone()));
        catalog.change(2, "a", "ab");
        assert_eq!(told(&server), Vec::<String>::new());
        server.set_initialized();
        let initialized =
            || ServersNotification::PluginInitialized(server.plugin_id);
        catalog.tell(initialized());
        catalog.change(3, "ab", "abc");
        assert_eq!(told(&server), [r#"open 2 "ab""#, r#"change 3 "c""#]);
        // The word of it can come after the catalog has seen it.
        catalog.tell(initialized());
        assert_eq!(told(&server), Vec::<String>::new());
    }
}
