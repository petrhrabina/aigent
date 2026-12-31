//! What is asked of the language servers of one folder and told to them. [`ServersRpc`] takes it from any
//! thread, and one thread does it over [`ServersOfFolder`].

use std::{
    borrow::Cow,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use anyhow::{Result, anyhow};
use crossbeam_channel::{Receiver, Sender};
use dyn_clone::DynClone;
use floem_rope::{Rope, RopeDelta};
use lsp_types::{
    CallHierarchyClientCapabilities, CallHierarchyIncomingCall,
    CallHierarchyIncomingCallsParams, CallHierarchyItem, CallHierarchyPrepareParams,
    ClientCapabilities, CodeAction, CodeActionCapabilityResolveSupport,
    CodeActionClientCapabilities, CodeActionContext, CodeActionKind,
    CodeActionKindLiteralSupport, CodeActionLiteralSupport, CodeActionParams,
    CodeActionResponse, CodeLens, CodeLensParams, Command,
    CompletionClientCapabilities, CompletionContext, CompletionItem,
    CompletionItemCapability, CompletionItemCapabilityResolveSupport,
    CompletionParams, CompletionResponse, CompletionTriggerKind, Diagnostic,
    DocumentFormattingParams, DocumentHighlight, DocumentHighlightParams,
    DocumentRangeFormattingParams, DocumentSymbolClientCapabilities,
    DocumentSymbolParams, DocumentSymbolResponse, ExecuteCommandParams,
    FailureHandlingKind, FoldingRange, FoldingRangeClientCapabilities,
    FoldingRangeParams, FormattingOptions, GotoCapability, GotoDefinitionParams,
    GotoDefinitionResponse, Hover, HoverClientCapabilities, HoverParams, InlayHint,
    InlayHintClientCapabilities, InlayHintParams,
    InlayHintWorkspaceClientCapabilities, InlineCompletionClientCapabilities,
    InlineCompletionParams, InlineCompletionResponse, InlineCompletionTriggerKind,
    Location, MarkupKind, MessageActionItemCapabilities,
    ParameterInformationSettings, PartialResultParams, Position,
    PrepareRenameResponse, PublishDiagnosticsClientCapabilities, Range,
    ReferenceContext, ReferenceParams, RenameClientCapabilities, RenameParams,
    SelectionRange, SelectionRangeParams, SemanticTokenType, SemanticTokens,
    SemanticTokensClientCapabilities, SemanticTokensClientCapabilitiesRequests,
    SemanticTokensFullOptions, SemanticTokensParams,
    SemanticTokensWorkspaceClientCapabilities, ShowMessageRequestClientCapabilities,
    SignatureHelp, SignatureHelpClientCapabilities, SignatureHelpContext,
    SignatureHelpParams, SignatureHelpTriggerKind, SignatureInformationSettings,
    SymbolInformation, TextDocumentClientCapabilities, TextDocumentIdentifier,
    TextDocumentItem, TextDocumentPositionParams,
    TextDocumentSyncClientCapabilities, TextEdit, TokenFormat, Url,
    VersionedTextDocumentIdentifier, WindowClientCapabilities,
    WorkDoneProgressParams, WorkspaceClientCapabilities, WorkspaceEdit,
    WorkspaceEditClientCapabilities, WorkspaceSymbolClientCapabilities,
    WorkspaceSymbolParams,
    request::{
        CallHierarchyIncomingCalls, CallHierarchyPrepare, CodeActionRequest,
        CodeActionResolveRequest, CodeLensRequest, CodeLensResolve, Completion,
        DocumentHighlightRequest, DocumentSymbolRequest, ExecuteCommand,
        FoldingRangeRequest, Formatting, GotoDefinition, GotoImplementation,
        GotoImplementationResponse, GotoTypeDefinition, GotoTypeDefinitionParams,
        GotoTypeDefinitionResponse, HoverRequest, InlayHintRequest,
        InlineCompletionRequest, PrepareRenameRequest, RangeFormatting, References,
        Rename, Request, ResolveCompletionItem, SelectionRangeRequest,
        SemanticTokensFullRequest, SignatureHelpRequest, WorkspaceSymbolRequest,
    },
};
use parking_lot::Mutex;
use process::Environment;
use psp_types::StartLspServerParams;
use rpc::{
    RequestId, RpcError,
    core::CoreRpcHandler,
    plugin::{PluginId, VoltID},
    proxy::Abilities,
    style::LineStyle,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

use buffer::language_id_from_path;

use crate::{
    document_change::DocumentChange,
    given::Given,
    psp::{CloneableCallback, PluginServerRpcHandler, RpcCallback},
};

/// A server that a plugin wants to have.
pub(crate) struct ServerToStart {
    pub(crate) params: StartLspServerParams,
    pub(crate) workspace: Option<PathBuf>,
    pub(crate) volt_id: VoltID,
    pub(crate) volt_display_name: String,
    pub(crate) spawner: PluginServerRpcHandler,
    pub(crate) plugin_id: PluginId,
    pub(crate) pwd: Option<PathBuf>,
    /// Disconnects when the plugin has ended.
    pub(crate) spawner_ended: Receiver<()>,
}

pub(crate) enum ServersMessage {
    Start(Box<ServerToStart>),
    ServerRequest {
        plugin_id: Option<PluginId>,
        request_sent: Option<Arc<AtomicUsize>>,
        asked_by: Option<RequestId>,
        method: Cow<'static, str>,
        params: Value,
        language_id: Option<String>,
        path: Option<PathBuf>,
        check: bool,
        f: Box<dyn CloneableCallback<Value, RpcError>>,
    },
    ServerNotification {
        plugin_id: Option<PluginId>,
        method: Cow<'static, str>,
        params: Value,
        language_id: Option<String>,
        path: Option<PathBuf>,
        check: bool,
    },
    Cancel(RequestId),
    Abilities {
        language_id: String,
        path: PathBuf,
        f: Box<dyn RpcCallback<Abilities, RpcError>>,
    },
    FormatSemanticTokens {
        plugin_id: PluginId,
        tokens: SemanticTokens,
        text: Rope,
        f: Box<dyn RpcCallback<Vec<LineStyle>, RpcError>>,
    },
    DidOpenTextDocument {
        document: TextDocumentItem,
    },
    DidCloseTextDocument {
        language_id: String,
        document: TextDocumentIdentifier,
    },
    DidChangeTextDocument(DocumentChange),
    DidSaveTextDocument {
        language_id: String,
        path: PathBuf,
        text_document: TextDocumentIdentifier,
        text: Rope,
    },
    Handler(ServersNotification),
    Shutdown,
}

/// What has happened to the servers of a folder, or is to happen with them all.
pub enum ServersNotification {
    /// A plugin or a language server runs.
    PluginServerLoaded(PluginServerRpcHandler),
    /// A plugin has said what it can do. This can come before the plugin itself does.
    PluginInitialized(PluginId),
    /// The process of a language server has ended, by itself or as it was told to.
    ServerStopped(PluginId),
    /// Ends all that runs and starts what the open files need.
    RestartServers,
    /// [`Plugins::hear`](crate::Plugins::hear) has something to do.
    PluginsWoken,
    /// Ends all that runs.
    Shutdown,
}

/// The way to the servers of one folder, from any thread. A copy leads to the same ones.
#[derive(Clone)]
pub struct ServersRpc {
    /// Takes what they say by themselves.
    pub core_rpc: CoreRpcHandler,
    /// For the programs of the user, such as language servers.
    pub environment: Environment,
    plugin_tx: Sender<ServersMessage>,
    plugin_rx: Arc<Mutex<Option<Receiver<ServersMessage>>>>,
    pub(crate) given: Arc<Mutex<Given>>,
    /// The request of the app that this handler asks for, if there is one.
    asked_by: Option<RequestId>,
    /// The edits that servers wait for, by the number the app has got them with.
    edits: Arc<Mutex<Edits>>,
}

/// The servers that wait until their edit is done, and the ids of their requests.
#[derive(Default)]
struct Edits {
    last: u64,
    waiting: HashMap<u64, (PluginServerRpcHandler, jsonrpc_lite::Id)>,
}

impl ServersRpc {
    /// Nothing runs yet. What starts gets `environment`.
    #[must_use]
    pub fn new(core_rpc: CoreRpcHandler, environment: Environment) -> Self {
        let (plugin_tx, plugin_rx) = crossbeam_channel::unbounded();
        Self {
            environment,
            given: Arc::new(Mutex::new(Given::new(core_rpc.clone()))),
            core_rpc,
            asked_by: None,
            edits: Arc::default(),
            plugin_tx,
            plugin_rx: Arc::new(Mutex::new(Some(plugin_rx))),
        }
    }

    /// The same handler, whose requests end when [`Self::cancel`] is called with this number.
    #[must_use]
    pub(crate) fn for_request(&self, id: RequestId) -> Self {
        Self {
            asked_by: Some(id),
            ..self.clone()
        }
    }

    /// Takes back all that the plugin has given, and takes nothing more from it.
    pub fn take_back(&self, plugin: PluginId) {
        self.given.lock().take_back(plugin);
    }

    /// Has [`Plugins::hear`](crate::Plugins::hear) called on the thread of the servers.
    pub fn wake_plugins(&self) {
        if self.notify(ServersNotification::PluginsWoken).is_err() {
            tracing::debug!("the servers of the folder have ended already");
        }
    }

    /// The first plugin or server that has said it runs, for a test that has no loop.
    ///
    /// # Panics
    ///
    /// Panics when there comes none.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn first_loaded(&self) -> PluginServerRpcHandler {
        let messages = self.plugin_rx.lock().take().expect("there is no loop");
        let mut loaded = messages.iter().filter_map(|told| match told {
            ServersMessage::Handler(ServersNotification::PluginServerLoaded(
                plugin,
            )) => Some(plugin),
            _ => None,
        });
        loaded.next().expect("a plugin has started")
    }

    /// Gives up what was asked for the request of the app. It ends with an error then.
    pub(crate) fn cancel(&self, id: RequestId) {
        if let Err(err) = self.plugin_tx.send(ServersMessage::Cancel(id)) {
            tracing::error!("{:?}", err);
        }
    }

    /// What the servers of the file can be asked for.
    pub(crate) fn abilities(
        &self,
        path: &Path,
        f: impl FnOnce(Result<Abilities, RpcError>) + Send + 'static,
    ) {
        let language_id = language_id_from_path(path).unwrap_or("").to_string();
        let asked = ServersMessage::Abilities {
            language_id,
            path: path.to_path_buf(),
            f: Box::new(f),
        };
        if let Err(err) = self.plugin_tx.send(asked) {
            tracing::error!("{:?}", err);
        }
    }

    pub(crate) fn ask_for_edit(
        &self,
        server: PluginServerRpcHandler,
        id: jsonrpc_lite::Id,
        edit: WorkspaceEdit,
    ) {
        let number = {
            let mut edits = self.edits.lock();
            edits.last += 1;
            let number = edits.last;
            edits.waiting.insert(number, (server, id));
            number
        };
        self.core_rpc.apply_edit(number, edit);
    }

    /// Tells the server how the edit that it has asked for ended.
    pub(crate) fn edit_applied(&self, number: u64, failure: Option<&str>) {
        let waiting = self.edits.lock().waiting.remove(&number);
        let Some((server, id)) = waiting else {
            tracing::warn!("no server waits for the edit {number}");
            return;
        };
        let answer = serde_json::json!({
            "applied": failure.is_none(),
            "failureReason": failure,
        });
        server.answer_later(id, &answer);
    }

    /// What comes for the servers. Whoever has it does it.
    ///
    /// # Panics
    ///
    /// Panics when it is called a second time.
    pub(crate) fn take_messages(&self) -> Receiver<ServersMessage> {
        let messages = self.plugin_rx.lock().take();
        messages.expect("the loop of the servers runs once")
    }

    /// Has a server of a plugin started.
    pub(crate) fn start_server(&self, server: ServerToStart) -> Result<()> {
        self.plugin_tx
            .send(ServersMessage::Start(Box::new(server)))
            .map_err(|_| anyhow!("the servers of the folder have ended"))
    }

    /// Ends the catalog and its plugins. A catalog that has ended already, as after an
    /// earlier call, has no one left to tell, which is no error.
    pub(crate) fn shutdown(&self) {
        if self.notify(ServersNotification::Shutdown).is_err()
            || self.plugin_tx.send(ServersMessage::Shutdown).is_err()
        {
            tracing::debug!("the plugin catalog has ended already");
        }
    }

    fn notify(&self, notification: ServersNotification) -> Result<()> {
        self.plugin_tx
            .send(ServersMessage::Handler(notification))
            .map_err(|e| anyhow!(e.to_string()))?;
        Ok(())
    }

    fn send_request_to_all_plugins<P, Resp>(
        &self,
        method: &'static str,
        params: P,
        language_id: Option<String>,
        path: Option<PathBuf>,
        cb: impl FnOnce(PluginId, Result<Resp, RpcError>) + Clone + Send + 'static,
    ) where
        P: Serialize,
        Resp: DeserializeOwned,
    {
        let got_success = Arc::new(AtomicBool::new(false));
        let request_sent = Arc::new(AtomicUsize::new(0));
        let err_received = Arc::new(AtomicUsize::new(0));
        let failure = Arc::new(Mutex::new(None));
        self.send_request(
            None,
            Some(request_sent.clone()),
            method,
            params,
            language_id,
            path,
            true,
            move |plugin_id, result| {
                if got_success.load(Ordering::Acquire) {
                    return;
                }
                let is_null = matches!(result, Ok(Value::Null));
                let result = match result {
                    Ok(value) => match serde_json::from_value::<Resp>(value) {
                        Ok(item) => {
                            got_success.store(true, Ordering::Release);
                            Ok(item)
                        }
                        // As the protocol has it for no hover, no definition and so on.
                        Err(_) if is_null => Err(RpcError {
                            code: 0,
                            message: RpcError::NOTHING.to_string(),
                        }),
                        Err(err) => Err(RpcError {
                            code: 0,
                            message: format!(
                                "deserialize error: the answer to {method} is \
                                 not understood: {err}"
                            ),
                        }),
                    },
                    Err(e) => Err(e),
                };
                if let Err(err) = &result {
                    // Of all errors the one that says something is wrong is told, not that the
                    // others are for other files.
                    if !err.is_expected() {
                        failure.lock().get_or_insert_with(|| err.clone());
                    }
                    let result = match failure.lock().clone() {
                        Some(err) => Err(err),
                        None => result,
                    };
                    let rx = err_received.fetch_add(1, Ordering::Relaxed) + 1;
                    if request_sent.load(Ordering::Acquire) == rx {
                        cb(plugin_id, result);
                    }
                } else {
                    cb(plugin_id, result);
                }
            },
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    pub(crate) fn send_request<P: Serialize>(
        &self,
        plugin_id: Option<PluginId>,
        request_sent: Option<Arc<AtomicUsize>>,
        method: impl Into<Cow<'static, str>>,
        params: P,
        language_id: Option<String>,
        path: Option<PathBuf>,
        check: bool,
        f: impl FnOnce(PluginId, Result<Value, RpcError>) + Send + DynClone + 'static,
    ) {
        let params = serde_json::to_value(params)
            .expect("the parameters of the protocol are plain data");
        let rpc = ServersMessage::ServerRequest {
            plugin_id,
            request_sent,
            asked_by: self.asked_by,
            method: method.into(),
            params,
            language_id,
            path,
            check,
            f: Box::new(f),
        };
        if let Err(err) = self.plugin_tx.send(rpc) {
            tracing::error!("{:?}", err);
        }
    }

    pub(crate) fn send_notification<P: Serialize>(
        &self,
        plugin_id: Option<PluginId>,
        method: impl Into<Cow<'static, str>>,
        params: P,
        language_id: Option<String>,
        path: Option<PathBuf>,
        check: bool,
    ) {
        let params = serde_json::to_value(params)
            .expect("the parameters of the protocol are plain data");
        let rpc = ServersMessage::ServerNotification {
            plugin_id,
            method: method.into(),
            params,
            language_id,
            path,
            check,
        };
        if let Err(err) = self.plugin_tx.send(rpc) {
            tracing::error!("{:?}", err);
        }
    }

    pub(crate) fn format_semantic_tokens(
        &self,
        plugin_id: PluginId,
        tokens: SemanticTokens,
        text: Rope,
        f: Box<dyn RpcCallback<Vec<LineStyle>, RpcError>>,
    ) {
        if let Err(err) = self.plugin_tx.send(ServersMessage::FormatSemanticTokens {
            plugin_id,
            tokens,
            text,
            f,
        }) {
            tracing::error!("{:?}", err);
        }
    }

    pub(crate) fn did_save_text_document(&self, path: &Path, text: Rope) {
        let Some(uri) = file_uri(path) else {
            return;
        };
        let text_document = TextDocumentIdentifier::new(uri);
        let language_id = language_id_from_path(path).unwrap_or("").to_string();
        if let Err(err) = self.plugin_tx.send(ServersMessage::DidSaveTextDocument {
            language_id,
            text_document,
            path: path.into(),
            text,
        }) {
            tracing::error!("{:?}", err);
        }
    }

    /// Tells of the edits of one change, each in the text after the one before it.
    pub(crate) fn did_change_text_document(
        &self,
        path: &Path,
        rev: u64,
        deltas: Vec<RopeDelta>,
        text: Rope,
        new_text: Rope,
    ) {
        let Some(uri) = file_uri(path) else {
            return;
        };
        let document =
            VersionedTextDocumentIdentifier::new(uri, buffer::version(rev));
        let language_id = language_id_from_path(path).unwrap_or("").to_string();
        let change =
            DocumentChange::new(language_id, document, deltas, text, new_text);
        let change = ServersMessage::DidChangeTextDocument(change);
        if let Err(err) = self.plugin_tx.send(change) {
            tracing::error!("{:?}", err);
        }
    }

    pub(crate) fn get_definition(
        &self,
        path: &Path,
        position: Position,
        cb: impl FnOnce(PluginId, Result<GotoDefinitionResponse, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = GotoDefinition::METHOD;
        let params = GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position,
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };

        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn get_type_definition(
        &self,
        path: &Path,
        position: Position,
        cb: impl FnOnce(PluginId, Result<GotoTypeDefinitionResponse, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = GotoTypeDefinition::METHOD;
        let params = GotoTypeDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position,
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };

        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn call_hierarchy_incoming(
        &self,
        path: &Path,
        item: CallHierarchyItem,
        cb: impl FnOnce(
            PluginId,
            Result<Option<Vec<CallHierarchyIncomingCall>>, RpcError>,
        ) + Clone
        + Send
        + 'static,
    ) {
        let method = CallHierarchyIncomingCalls::METHOD;
        let params = CallHierarchyIncomingCallsParams {
            item,
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };

        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn show_call_hierarchy(
        &self,
        path: &Path,
        position: Position,
        cb: impl FnOnce(PluginId, Result<Option<Vec<CallHierarchyItem>>, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = CallHierarchyPrepare::METHOD;
        let params = CallHierarchyPrepareParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position,
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
        };

        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn get_references(
        &self,
        path: &Path,
        position: Position,
        cb: impl FnOnce(PluginId, Result<Vec<Location>, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = References::METHOD;
        let params = ReferenceParams {
            text_document_position: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position,
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
            context: ReferenceContext {
                include_declaration: false,
            },
        };

        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn get_lsp_folding_range(
        &self,
        path: &Path,
        cb: impl FnOnce(
            PluginId,
            std::result::Result<Option<Vec<FoldingRange>>, RpcError>,
        ) + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = FoldingRangeRequest::METHOD;
        let params = FoldingRangeParams {
            text_document: TextDocumentIdentifier { uri },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };

        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn go_to_implementation(
        &self,
        path: &Path,
        position: Position,
        cb: impl FnOnce(PluginId, Result<Option<GotoImplementationResponse>, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = GotoImplementation::METHOD;
        let params = GotoTypeDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position,
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };

        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn get_code_actions(
        &self,
        path: &Path,
        range: Range,
        diagnostics: Vec<Diagnostic>,
        cb: impl FnOnce(PluginId, Result<CodeActionResponse, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = CodeActionRequest::METHOD;
        let params = CodeActionParams {
            text_document: TextDocumentIdentifier { uri },
            range,
            context: CodeActionContext {
                diagnostics,
                only: None,
                trigger_kind: None,
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };
        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn get_code_lens(
        &self,
        path: &Path,
        cb: impl FnOnce(PluginId, Result<Option<Vec<CodeLens>>, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = CodeLensRequest::METHOD;
        let params = CodeLensParams {
            text_document: TextDocumentIdentifier { uri },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };

        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());

        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn get_code_lens_resolve(
        &self,
        path: &Path,
        code_lens: &CodeLens,
        cb: impl FnOnce(PluginId, Result<CodeLens, RpcError>) + Clone + Send + 'static,
    ) {
        let method = CodeLensResolve::METHOD;
        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());

        self.send_request_to_all_plugins(
            method,
            code_lens,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn get_inlay_hints(
        &self,
        path: &Path,
        range: Range,
        cb: impl FnOnce(PluginId, Result<Vec<InlayHint>, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = InlayHintRequest::METHOD;
        let params = InlayHintParams {
            text_document: TextDocumentIdentifier { uri },
            work_done_progress_params: WorkDoneProgressParams::default(),
            range,
        };
        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn get_inline_completions(
        &self,
        path: &Path,
        position: Position,
        trigger_kind: InlineCompletionTriggerKind,
        cb: impl FnOnce(PluginId, Result<InlineCompletionResponse, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = InlineCompletionRequest::METHOD;
        let params = InlineCompletionParams {
            text_document_position: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position,
            },
            context: lsp_types::InlineCompletionContext {
                trigger_kind,
                selected_completion_info: None,
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
        };
        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn get_document_symbols(
        &self,
        path: &Path,
        cb: impl FnOnce(PluginId, Result<DocumentSymbolResponse, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = DocumentSymbolRequest::METHOD;
        let params = DocumentSymbolParams {
            text_document: TextDocumentIdentifier { uri },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };
        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    /// Of the servers for the file at `path`: those of other languages would answer sooner that they
    /// know of none.
    pub(crate) fn get_workspace_symbols(
        &self,
        path: &Path,
        query: String,
        cb: impl FnOnce(PluginId, Result<Vec<SymbolInformation>, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let method = WorkspaceSymbolRequest::METHOD;
        let params = WorkspaceSymbolParams {
            query,
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };
        let language_id = language_id_from_path(path).unwrap_or("").to_string();
        let path = Some(path.to_path_buf());
        self.send_request_to_all_plugins(
            method,
            params,
            Some(language_id),
            path,
            cb,
        );
    }

    pub(crate) fn get_document_highlights(
        &self,
        path: &Path,
        position: Position,
        cb: impl FnOnce(PluginId, Result<Option<Vec<DocumentHighlight>>, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = DocumentHighlightRequest::METHOD;
        let params = DocumentHighlightParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position,
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };
        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    /// Formats the range, or the whole file when there is none.
    pub(crate) fn get_document_formatting(
        &self,
        path: &Path,
        range: Option<Range>,
        options: FormattingOptions,
        cb: impl FnOnce(PluginId, Result<Vec<TextEdit>, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let text_document = TextDocumentIdentifier { uri };
        let work_done_progress_params = WorkDoneProgressParams::default();
        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        let path = Some(path.to_path_buf());
        match range {
            Some(range) => self.send_request_to_all_plugins(
                RangeFormatting::METHOD,
                DocumentRangeFormattingParams {
                    text_document,
                    range,
                    options,
                    work_done_progress_params,
                },
                language_id,
                path,
                cb,
            ),
            None => self.send_request_to_all_plugins(
                Formatting::METHOD,
                DocumentFormattingParams {
                    text_document,
                    options,
                    work_done_progress_params,
                },
                language_id,
                path,
                cb,
            ),
        }
    }

    pub(crate) fn prepare_rename(
        &self,
        path: &Path,
        position: Position,
        cb: impl FnOnce(PluginId, Result<PrepareRenameResponse, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = PrepareRenameRequest::METHOD;
        let params = TextDocumentPositionParams {
            text_document: TextDocumentIdentifier { uri },
            position,
        };
        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn rename(
        &self,
        path: &Path,
        position: Position,
        new_name: String,
        cb: impl FnOnce(PluginId, Result<WorkspaceEdit, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = Rename::METHOD;
        let params = RenameParams {
            text_document_position: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position,
            },
            new_name,
            work_done_progress_params: WorkDoneProgressParams::default(),
        };
        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn get_semantic_tokens(
        &self,
        path: &Path,
        cb: impl FnOnce(PluginId, Result<SemanticTokens, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = SemanticTokensFullRequest::METHOD;
        let params = SemanticTokensParams {
            text_document: TextDocumentIdentifier { uri },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };
        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn get_selection_range(
        &self,
        path: &Path,
        positions: Vec<Position>,
        cb: impl FnOnce(PluginId, Result<Vec<SelectionRange>, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = SelectionRangeRequest::METHOD;
        let params = SelectionRangeParams {
            text_document: TextDocumentIdentifier { uri },
            positions,
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };
        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn hover(
        &self,
        path: &Path,
        position: Position,
        cb: impl FnOnce(PluginId, Result<Hover, RpcError>) + Clone + Send + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = HoverRequest::METHOD;
        let params = HoverParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position,
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
        };
        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());

        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn completion(
        &self,
        path: &Path,
        position: Position,
        typed: Option<String>,
        cb: impl FnOnce(PluginId, Result<CompletionResponse, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = Completion::METHOD;
        let trigger_kind = match typed {
            Some(_) => CompletionTriggerKind::TRIGGER_CHARACTER,
            None => CompletionTriggerKind::INVOKED,
        };
        let params = CompletionParams {
            text_document_position: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position,
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
            context: Some(CompletionContext {
                trigger_kind,
                trigger_character: typed,
            }),
        };
        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    /// Has the server carry out one of its own commands.
    pub(crate) fn execute_command(
        &self,
        plugin_id: PluginId,
        command: Command,
        cb: impl FnOnce(Result<Value, RpcError>) + Send + Clone + 'static,
    ) {
        let params = ExecuteCommandParams {
            command: command.command,
            arguments: command.arguments.unwrap_or_default(),
            work_done_progress_params: WorkDoneProgressParams::default(),
        };
        self.send_request(
            Some(plugin_id),
            None,
            ExecuteCommand::METHOD,
            params,
            None,
            None,
            true,
            move |_, result| cb(result),
        );
    }

    pub(crate) fn completion_resolve(
        &self,
        plugin_id: PluginId,
        item: CompletionItem,
        cb: impl FnOnce(Result<CompletionItem, RpcError>) + Send + Clone + 'static,
    ) {
        let method = ResolveCompletionItem::METHOD;
        self.send_request(
            Some(plugin_id),
            None,
            method,
            item,
            None,
            None,
            true,
            move |_, result| {
                let result = match result {
                    Ok(value) => serde_json::from_value::<CompletionItem>(value)
                        .map_err(|err| RpcError {
                            code: 0,
                            message: format!(
                                "completion item deserialize error: {err}"
                            ),
                        }),
                    Err(e) => Err(e),
                };
                cb(result);
            },
        );
    }

    pub(crate) fn signature_help(
        &self,
        path: &Path,
        position: Position,
        typed: Option<String>,
        cb: impl FnOnce(PluginId, Result<SignatureHelp, RpcError>)
        + Clone
        + Send
        + 'static,
    ) {
        let Some(uri) = file_uri(path) else {
            return cb(PluginId(0), Err(not_a_file_uri(path)));
        };
        let method = SignatureHelpRequest::METHOD;
        let params = SignatureHelpParams {
            context: Some(SignatureHelpContext {
                trigger_kind: match typed {
                    Some(_) => SignatureHelpTriggerKind::TRIGGER_CHARACTER,
                    None => SignatureHelpTriggerKind::INVOKED,
                },
                trigger_character: typed,
                is_retrigger: false,
                active_signature_help: None,
            }),
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position,
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
        };
        let language_id =
            Some(language_id_from_path(path).unwrap_or("").to_string());
        self.send_request_to_all_plugins(
            method,
            params,
            language_id,
            Some(path.to_path_buf()),
            cb,
        );
    }

    pub(crate) fn action_resolve(
        &self,
        item: CodeAction,
        plugin_id: PluginId,
        cb: impl FnOnce(Result<CodeAction, RpcError>) + Send + Clone + 'static,
    ) {
        let method = CodeActionResolveRequest::METHOD;
        self.send_request(
            Some(plugin_id),
            None,
            method,
            item,
            None,
            None,
            true,
            move |_, result| {
                let result = match result {
                    Ok(value) => serde_json::from_value::<CodeAction>(value)
                        .map_err(|err| RpcError {
                            code: 0,
                            message: format!(
                                "code_action item deserialize error: {err}"
                            ),
                        }),
                    Err(e) => Err(e),
                };
                cb(result);
            },
        );
    }

    pub(crate) fn did_open_document(
        &self,
        path: &Path,
        language_id: String,
        version: i32,
        text: String,
    ) {
        match Url::from_file_path(path) {
            Ok(path) => {
                if let Err(err) =
                    self.plugin_tx.send(ServersMessage::DidOpenTextDocument {
                        document: TextDocumentItem::new(
                            path,
                            language_id,
                            version,
                            text,
                        ),
                    })
                {
                    tracing::error!("{:?}", err);
                }
            }
            Err(()) => {
                tracing::error!("Failed to parse URL from file path: {path:?}");
            }
        }
    }

    pub(crate) fn did_close_document(&self, path: &Path, language_id: String) {
        let Ok(uri) = Url::from_file_path(path) else {
            tracing::error!("Failed to parse URL from file path: {path:?}");
            return;
        };
        let document = TextDocumentIdentifier::new(uri);
        if let Err(err) = self.plugin_tx.send(ServersMessage::DidCloseTextDocument {
            language_id,
            document,
        }) {
            tracing::error!("{:?}", err);
        }
    }

    /// Tells that a plugin or a language server runs.
    ///
    /// # Errors
    ///
    /// Fails when the servers of the folder have ended.
    pub fn plugin_server_loaded(
        &self,
        plugin: PluginServerRpcHandler,
    ) -> Result<()> {
        self.notify(ServersNotification::PluginServerLoaded(plugin))
    }

    /// Tells the catalog that the plugin has said what it can do.
    pub fn plugin_initialized(&self, plugin: PluginId) {
        let initialized = ServersNotification::PluginInitialized(plugin);
        if let Err(err) = self.notify(initialized) {
            // The catalog has ended, as it does when Lapce closes.
            tracing::debug!("a plugin has started after the catalog ended: {err:#}");
        }
    }

    pub(crate) fn server_stopped(&self, server: PluginId) -> Result<()> {
        self.notify(ServersNotification::ServerStopped(server))
    }

    /// Ends the language servers and starts those that an open file needs.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub(crate) fn restart_servers(&self) -> Result<()> {
        self.notify(ServersNotification::RestartServers)
    }
}

/// The URI of the file at `path` for a plugin or server, or `None`, which is logged, for a path
/// that is not absolute: the proxy only has files with a full path, so that is a bug of Lapce.
pub(crate) fn file_uri(path: &Path) -> Option<Url> {
    // The error carries nothing.
    let uri = Url::from_file_path(path).ok();
    if uri.is_none() {
        tracing::error!(
            "no plugin or server is asked about {path:?}, which is not an \
             absolute path and has no URI"
        );
    }
    uri
}

/// The URI of the workspace for a plugin or server to work in, or `None`, which is logged, for
/// a workspace whose path is not absolute: the plugin or server then starts without one.
#[must_use]
pub fn workspace_uri(workspace: &Path) -> Option<Url> {
    // The error carries nothing.
    let uri = Url::from_directory_path(workspace).ok();
    if uri.is_none() {
        tracing::error!(
            "plugins and servers are told of no workspace: {workspace:?} is \
             not an absolute path and has no URI"
        );
    }
    uri
}

/// The answer to a request about a `path` that [`file_uri`] gave no URI for.
fn not_a_file_uri(path: &Path) -> RpcError {
    RpcError {
        code: 0,
        message: format!("{} is not an absolute path", path.display()),
    }
}

/// The kinds of tokens by the protocol. A server can have others too.
const TOKEN_TYPES: [SemanticTokenType; 23] = [
    SemanticTokenType::NAMESPACE,
    SemanticTokenType::TYPE,
    SemanticTokenType::CLASS,
    SemanticTokenType::ENUM,
    SemanticTokenType::INTERFACE,
    SemanticTokenType::STRUCT,
    SemanticTokenType::TYPE_PARAMETER,
    SemanticTokenType::PARAMETER,
    SemanticTokenType::VARIABLE,
    SemanticTokenType::PROPERTY,
    SemanticTokenType::ENUM_MEMBER,
    SemanticTokenType::EVENT,
    SemanticTokenType::FUNCTION,
    SemanticTokenType::METHOD,
    SemanticTokenType::MACRO,
    SemanticTokenType::KEYWORD,
    SemanticTokenType::MODIFIER,
    SemanticTokenType::COMMENT,
    SemanticTokenType::STRING,
    SemanticTokenType::NUMBER,
    SemanticTokenType::REGEXP,
    SemanticTokenType::OPERATOR,
    SemanticTokenType::DECORATOR,
];

/// What the application can do, as a server or a plugin is told when it starts.
#[expect(
    clippy::too_many_lines,
    reason = "it is a table of what Aigent can do, as the protocol wants it"
)]
#[must_use]
pub fn client_capabilities() -> ClientCapabilities {
    // https://github.com/rust-lang/rust-analyzer/blob/master/docs/dev/lsp-extensions.md#server-status
    let mut experimental = Map::new();
    experimental.insert("serverStatusNotification".into(), true.into());
    let command_vec = ["rust-analyzer.runSingle", "rust-analyzer.debugSingle"]
        .map(Value::from)
        .to_vec();

    let mut commands = Map::new();
    experimental.insert("serverStatusNotification".into(), true.into());
    commands.insert("commands".into(), command_vec.into());
    experimental.insert("commands".into(), commands.into());
    ClientCapabilities {
        text_document: Some(TextDocumentClientCapabilities {
            synchronization: Some(TextDocumentSyncClientCapabilities {
                did_save: Some(true),
                dynamic_registration: Some(true),
                ..Default::default()
            }),
            completion: Some(CompletionClientCapabilities {
                completion_item: Some(CompletionItemCapability {
                    snippet_support: Some(true),
                    deprecated_support: Some(true),
                    label_details_support: Some(true),
                    documentation_format: Some(vec![
                        MarkupKind::Markdown,
                        MarkupKind::PlainText,
                    ]),
                    resolve_support: Some(CompletionItemCapabilityResolveSupport {
                        properties: vec!["additionalTextEdits".to_string()],
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            signature_help: Some(SignatureHelpClientCapabilities {
                signature_information: Some(SignatureInformationSettings {
                    documentation_format: Some(vec![
                        MarkupKind::Markdown,
                        MarkupKind::PlainText,
                    ]),
                    parameter_information: Some(ParameterInformationSettings {
                        label_offset_support: Some(true),
                    }),
                    active_parameter_support: Some(true),
                }),
                ..Default::default()
            }),
            hover: Some(HoverClientCapabilities {
                content_format: Some(vec![
                    MarkupKind::Markdown,
                    MarkupKind::PlainText,
                ]),
                ..Default::default()
            }),
            inlay_hint: Some(InlayHintClientCapabilities {
                ..Default::default()
            }),
            code_action: Some(CodeActionClientCapabilities {
                data_support: Some(true),
                disabled_support: Some(true),
                resolve_support: Some(CodeActionCapabilityResolveSupport {
                    properties: vec!["edit".to_string()],
                }),
                code_action_literal_support: Some(CodeActionLiteralSupport {
                    code_action_kind: CodeActionKindLiteralSupport {
                        value_set: vec![
                            CodeActionKind::EMPTY.as_str().to_string(),
                            CodeActionKind::QUICKFIX.as_str().to_string(),
                            CodeActionKind::REFACTOR.as_str().to_string(),
                            CodeActionKind::REFACTOR_EXTRACT.as_str().to_string(),
                            CodeActionKind::REFACTOR_INLINE.as_str().to_string(),
                            CodeActionKind::REFACTOR_REWRITE.as_str().to_string(),
                            CodeActionKind::SOURCE.as_str().to_string(),
                            CodeActionKind::SOURCE_ORGANIZE_IMPORTS
                                .as_str()
                                .to_string(),
                            "quickassist".to_string(),
                            "source.fixAll".to_string(),
                        ],
                    },
                }),
                ..Default::default()
            }),
            semantic_tokens: Some(SemanticTokensClientCapabilities {
                requests: SemanticTokensClientCapabilitiesRequests {
                    range: None,
                    full: Some(SemanticTokensFullOptions::Bool(true)),
                },
                token_types: TOKEN_TYPES.to_vec(),
                formats: vec![TokenFormat::RELATIVE],
                augments_syntax_tokens: Some(true),
                ..Default::default()
            }),
            rename: Some(RenameClientCapabilities {
                prepare_support: Some(true),
                ..Default::default()
            }),
            type_definition: Some(GotoCapability {
                // Note: This is explicitly specified rather than left to the Default because
                // of a bug in lsp-types https://github.com/gluon-lang/lsp-types/pull/244
                link_support: Some(false),
                ..Default::default()
            }),
            definition: Some(GotoCapability {
                link_support: Some(true),
                ..Default::default()
            }),
            publish_diagnostics: Some(PublishDiagnosticsClientCapabilities {
                ..Default::default()
            }),
            inline_completion: Some(InlineCompletionClientCapabilities {
                ..Default::default()
            }),
            call_hierarchy: Some(CallHierarchyClientCapabilities {
                dynamic_registration: Some(true),
            }),
            document_symbol: Some(DocumentSymbolClientCapabilities {
                hierarchical_document_symbol_support: Some(true),
                ..Default::default()
            }),
            folding_range: Some(FoldingRangeClientCapabilities {
                dynamic_registration: Some(false),
                range_limit: None,
                line_folding_only: Some(false),
                folding_range_kind: None,
                folding_range: None,
            }),
            ..Default::default()
        }),
        window: Some(WindowClientCapabilities {
            work_done_progress: Some(true),
            show_message: Some(ShowMessageRequestClientCapabilities {
                message_action_item: Some(MessageActionItemCapabilities {
                    additional_properties_support: Some(true),
                }),
            }),
            ..Default::default()
        }),
        workspace: Some(WorkspaceClientCapabilities {
            symbol: Some(WorkspaceSymbolClientCapabilities {
                ..Default::default()
            }),
            configuration: Some(false),
            workspace_folders: Some(true),
            workspace_edit: Some(WorkspaceEditClientCapabilities {
                document_changes: Some(true),
                // An edit is refused as a whole when it would create, rename or delete files.
                resource_operations: None,
                failure_handling: Some(FailureHandlingKind::Transactional),
                ..Default::default()
            }),
            apply_edit: Some(true),
            semantic_tokens: Some(SemanticTokensWorkspaceClientCapabilities {
                refresh_support: Some(true),
            }),
            inlay_hint: Some(InlayHintWorkspaceClientCapabilities {
                refresh_support: Some(true),
            }),
            ..Default::default()
        }),
        experimental: Some(experimental.into()),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use lsp_types::Position;
    use process::Environment;
    use rpc::core::CoreRpcHandler;

    use super::ServersRpc;

    /// A path without a URI is answered with an error, and no plugin is asked: the catalog's
    /// queue stays empty.
    #[test]
    fn a_request_about_a_path_that_is_not_absolute_is_answered_with_an_error() {
        let catalog =
            ServersRpc::new(CoreRpcHandler::new(), Environment::inherited());
        let (answered, answer) = crossbeam_channel::bounded(1);
        catalog.hover(
            Path::new("not/absolute.rs"),
            Position::new(0, 0),
            move |_, result| answered.send(result).unwrap(),
        );
        let err = answer.try_recv().expect("answered at once").unwrap_err();
        assert!(err.message.contains("not an absolute path"), "{err:?}");

        // Neither is a server told of a change to it.
        catalog.did_save_text_document(Path::new("not/absolute.rs"), "".into());
        let queued = catalog.plugin_rx.lock().take().unwrap();
        assert!(queued.try_recv().is_err(), "the catalog was asked");
    }
}
