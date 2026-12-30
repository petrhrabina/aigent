mod abilities;
pub mod catalog;
pub(crate) mod dap;
mod document_change;
mod given;
pub mod lsp;
pub mod psp;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod wasi;

use std::{
    borrow::Cow,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::{Result, anyhow};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use dyn_clone::DynClone;
use flate2::read::GzDecoder;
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
use paths::Directory;
use process::Environment;
use rpc::{
    RequestId, RpcError,
    core::CoreRpcHandler,
    dap_types::{self, DapId, RunDebugConfig, SourceBreakpoint, ThreadId},
    plugin::{PluginId, VoltID, VoltInfo, VoltMetadata},
    proxy::{Abilities, ProxyRpcHandler},
    style::LineStyle,
    terminal::TermId,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use tar::Archive;
use tempfile::TempDir;

use self::{
    catalog::PluginCatalog,
    dap::DapRpcHandler,
    document_change::DocumentChange,
    given::Given,
    psp::{CloneableCallback, PluginServerRpcHandler, RpcCallback},
    wasi::load_volt,
};
use buffer::language_id_from_path;

#[expect(
    clippy::large_enum_variant,
    reason = "it is made once and moved a few times, a box would be one more allocation for each"
)]
pub enum PluginCatalogRpc {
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
    DapVariable {
        dap_id: DapId,
        reference: usize,
        f: Box<dyn RpcCallback<Vec<dap_types::Variable>, RpcError>>,
    },
    DapGetScopes {
        dap_id: DapId,
        frame_id: usize,
        f: Box<
            dyn RpcCallback<
                    Vec<(dap_types::Scope, Vec<dap_types::Variable>)>,
                    RpcError,
                >,
        >,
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
    Handler(PluginCatalogNotification),
    Shutdown,
}

pub enum PluginCatalogNotification {
    UpdatePluginConfigs(HashMap<String, HashMap<String, serde_json::Value>>),
    UnactivatedVolts(Vec<VoltMetadata>),
    PluginServerLoaded(PluginServerRpcHandler),
    /// The process of a language server has ended, by itself or as it was told to.
    ServerStopped(PluginId),
    /// Ends all that runs and starts what the open files need.
    RestartServers,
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
    DapLoaded(DapRpcHandler),
    DapDisconnected(DapId),
    DapStart {
        config: RunDebugConfig,
        breakpoints: HashMap<PathBuf, Vec<SourceBreakpoint>>,
    },
    DapProcessId {
        dap_id: DapId,
        process_id: Option<u32>,
        term_id: TermId,
    },
    DapContinue {
        dap_id: DapId,
        thread_id: ThreadId,
    },
    DapStepOver {
        dap_id: DapId,
        thread_id: ThreadId,
    },
    DapStepInto {
        dap_id: DapId,
        thread_id: ThreadId,
    },
    DapStepOut {
        dap_id: DapId,
        thread_id: ThreadId,
    },
    DapPause {
        dap_id: DapId,
        thread_id: ThreadId,
    },
    DapStop {
        dap_id: DapId,
    },
    DapDisconnect {
        dap_id: DapId,
    },
    DapRestart {
        dap_id: DapId,
        breakpoints: HashMap<PathBuf, Vec<SourceBreakpoint>>,
    },
    DapSetBreakpoints {
        dap_id: DapId,
        path: PathBuf,
        breakpoints: Vec<SourceBreakpoint>,
    },
    RegisterDebuggerType {
        debugger_type: String,
        program: String,
        args: Option<Vec<String>>,
    },
    Shutdown,
}

#[derive(Clone)]
pub struct PluginCatalogRpcHandler {
    pub core_rpc: CoreRpcHandler,
    /// For the programs of the user, such as language servers.
    pub(crate) environment: Environment,
    proxy_rpc: ProxyRpcHandler,
    plugin_tx: Sender<PluginCatalogRpc>,
    plugin_rx: Arc<Mutex<Option<Receiver<PluginCatalogRpc>>>>,
    given: Arc<Mutex<Given>>,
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

impl PluginCatalogRpcHandler {
    #[must_use]
    pub fn new(
        core_rpc: CoreRpcHandler,
        proxy_rpc: ProxyRpcHandler,
        environment: Environment,
    ) -> Self {
        let (plugin_tx, plugin_rx) = crossbeam_channel::unbounded();
        Self {
            environment,
            given: Arc::new(Mutex::new(Given::new(core_rpc.clone()))),
            core_rpc,
            proxy_rpc,
            asked_by: None,
            edits: Arc::default(),
            plugin_tx,
            plugin_rx: Arc::new(Mutex::new(Some(plugin_rx))),
        }
    }

    /// The same handler, whose requests end when [`Self::cancel`] is called with this number.
    #[must_use]
    pub fn for_request(&self, id: RequestId) -> Self {
        Self {
            asked_by: Some(id),
            ..self.clone()
        }
    }

    /// Gives up what was asked for the request of the app. It ends with an error then.
    pub fn cancel(&self, id: RequestId) {
        if let Err(err) = self.plugin_tx.send(PluginCatalogRpc::Cancel(id)) {
            tracing::error!("{:?}", err);
        }
    }

    /// What the servers of the file can be asked for.
    pub fn abilities(
        &self,
        path: &Path,
        f: impl FnOnce(Result<Abilities, RpcError>) + Send + 'static,
    ) {
        let language_id = language_id_from_path(path).unwrap_or("").to_string();
        let asked = PluginCatalogRpc::Abilities {
            language_id,
            path: path.to_path_buf(),
            f: Box::new(f),
        };
        if let Err(err) = self.plugin_tx.send(asked) {
            tracing::error!("{:?}", err);
        }
    }

    fn ask_for_edit(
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
    pub fn edit_applied(&self, number: u64, failure: Option<&str>) {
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

    /// Handles what comes for the plugins until nobody can send more.
    ///
    /// # Panics
    ///
    /// Panics when it is called a second time.
    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each message, and all it does is to pass it on"
    )]
    pub fn mainloop(&self, plugin: &mut PluginCatalog) {
        let plugin_rx = self
            .plugin_rx
            .lock()
            .take()
            .expect("the loop of the plugins runs once");
        loop {
            let msg = match plugin.next_end() {
                Some(end) => plugin_rx.recv_deadline(end),
                None => plugin_rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let msg = match msg {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => {
                    plugin.end_idle();
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            match msg {
                PluginCatalogRpc::ServerRequest {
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
                    plugin.handle_server_request(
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
                PluginCatalogRpc::ServerNotification {
                    plugin_id,
                    method,
                    params,
                    language_id,
                    path,
                    check,
                } => {
                    plugin.handle_server_notification(
                        plugin_id,
                        method,
                        params,
                        language_id,
                        path,
                        check,
                    );
                }
                PluginCatalogRpc::Cancel(asked_by) => plugin.cancel(asked_by),
                PluginCatalogRpc::Abilities {
                    language_id,
                    path,
                    f,
                } => f.call(Ok(plugin.abilities_for(&language_id, &path))),
                PluginCatalogRpc::Handler(notification) => {
                    plugin.handle_notification(notification);
                }
                PluginCatalogRpc::FormatSemanticTokens {
                    plugin_id,
                    tokens,
                    text,
                    f,
                } => {
                    plugin.format_semantic_tokens(plugin_id, tokens, text, f);
                }
                PluginCatalogRpc::DidOpenTextDocument { document } => {
                    plugin.handle_did_open_text_document(&document);
                }
                PluginCatalogRpc::DidCloseTextDocument {
                    language_id,
                    document,
                } => {
                    plugin.handle_did_close_text_document(&language_id, &document);
                }
                PluginCatalogRpc::DidSaveTextDocument {
                    language_id,
                    path,
                    text_document,
                    text,
                } => {
                    plugin.handle_did_save_text_document(
                        &language_id,
                        &path,
                        &text_document,
                        &text,
                    );
                }
                PluginCatalogRpc::DidChangeTextDocument(change) => {
                    plugin.handle_did_change_text_document(change);
                }
                PluginCatalogRpc::DapVariable {
                    dap_id,
                    reference,
                    f,
                } => {
                    plugin.dap_variable(dap_id, reference, f);
                }
                PluginCatalogRpc::DapGetScopes {
                    dap_id,
                    frame_id,
                    f,
                } => {
                    plugin.dap_get_scopes(dap_id, frame_id, f);
                }
                PluginCatalogRpc::Shutdown => {
                    return;
                }
            }
        }
    }

    /// Ends the catalog and its plugins. A catalog that has ended already, as after an
    /// earlier call, has no one left to tell, which is no error.
    pub fn shutdown(&self) {
        if self
            .catalog_notification(PluginCatalogNotification::Shutdown)
            .is_err()
            || self.plugin_tx.send(PluginCatalogRpc::Shutdown).is_err()
        {
            tracing::debug!("the plugin catalog has ended already");
        }
    }

    fn catalog_notification(
        &self,
        notification: PluginCatalogNotification,
    ) -> Result<()> {
        self.plugin_tx
            .send(PluginCatalogRpc::Handler(notification))
            .map_err(|e| anyhow!(e.to_string()))?;
        Ok(())
    }

    /// Tells the catalog, from a thread that has no one else to tell.
    fn tell(&self, notification: PluginCatalogNotification) {
        if let Err(err) = self.catalog_notification(notification) {
            tracing::error!("{:?}", err);
        }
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
        let rpc = PluginCatalogRpc::ServerRequest {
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
        let rpc = PluginCatalogRpc::ServerNotification {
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

    pub fn format_semantic_tokens(
        &self,
        plugin_id: PluginId,
        tokens: SemanticTokens,
        text: Rope,
        f: Box<dyn RpcCallback<Vec<LineStyle>, RpcError>>,
    ) {
        if let Err(err) =
            self.plugin_tx.send(PluginCatalogRpc::FormatSemanticTokens {
                plugin_id,
                tokens,
                text,
                f,
            })
        {
            tracing::error!("{:?}", err);
        }
    }

    pub fn did_save_text_document(&self, path: &Path, text: Rope) {
        let Some(uri) = file_uri(path) else {
            return;
        };
        let text_document = TextDocumentIdentifier::new(uri);
        let language_id = language_id_from_path(path).unwrap_or("").to_string();
        if let Err(err) =
            self.plugin_tx.send(PluginCatalogRpc::DidSaveTextDocument {
                language_id,
                text_document,
                path: path.into(),
                text,
            })
        {
            tracing::error!("{:?}", err);
        }
    }

    /// Tells of the edits of one change, each in the text after the one before it.
    pub fn did_change_text_document(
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
        let change = PluginCatalogRpc::DidChangeTextDocument(change);
        if let Err(err) = self.plugin_tx.send(change) {
            tracing::error!("{:?}", err);
        }
    }

    pub fn get_definition(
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

    pub fn get_type_definition(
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

    pub fn call_hierarchy_incoming(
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

    pub fn show_call_hierarchy(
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

    pub fn get_references(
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

    pub fn get_lsp_folding_range(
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

    pub fn go_to_implementation(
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

    pub fn get_code_actions(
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

    pub fn get_code_lens(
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

    pub fn get_code_lens_resolve(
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

    pub fn get_inlay_hints(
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

    pub fn get_inline_completions(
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

    pub fn get_document_symbols(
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
    pub fn get_workspace_symbols(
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

    pub fn get_document_highlights(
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
    pub fn get_document_formatting(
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

    pub fn prepare_rename(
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

    pub fn rename(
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

    pub fn get_semantic_tokens(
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

    pub fn get_selection_range(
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

    pub fn hover(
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

    pub fn completion(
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
    pub fn execute_command(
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

    pub fn completion_resolve(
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

    pub fn signature_help(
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

    pub fn action_resolve(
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

    pub fn did_open_document(
        &self,
        path: &Path,
        language_id: String,
        version: i32,
        text: String,
    ) {
        match Url::from_file_path(path) {
            Ok(path) => {
                if let Err(err) =
                    self.plugin_tx.send(PluginCatalogRpc::DidOpenTextDocument {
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

    pub fn did_close_document(&self, path: &Path, language_id: String) {
        let Ok(uri) = Url::from_file_path(path) else {
            tracing::error!("Failed to parse URL from file path: {path:?}");
            return;
        };
        let document = TextDocumentIdentifier::new(uri);
        if let Err(err) =
            self.plugin_tx.send(PluginCatalogRpc::DidCloseTextDocument {
                language_id,
                document,
            })
        {
            tracing::error!("{:?}", err);
        }
    }

    /// Hands over plugins that wait for what activates them.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn unactivated_volts(&self, volts: Vec<VoltMetadata>) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::UnactivatedVolts(volts))
    }

    pub(crate) fn plugin_server_loaded(
        &self,
        plugin: PluginServerRpcHandler,
    ) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::PluginServerLoaded(
            plugin,
        ))
    }

    pub(crate) fn server_stopped(&self, server: PluginId) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::ServerStopped(server))
    }

    /// Ends the language servers and starts those that an open file needs.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn restart_servers(&self) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::RestartServers)
    }

    /// Gives the plugins their settings, by the names of the plugins.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn update_plugin_configs(
        &self,
        configs: HashMap<String, HashMap<String, serde_json::Value>>,
    ) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::UpdatePluginConfigs(
            configs,
        ))
    }

    /// Downloads the plugin and starts it.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn install_volt(&self, volt: VoltInfo) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::InstallVolt(volt))
    }

    /// Ends the plugin and its servers.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn stop_volt(&self, volt: VoltInfo) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::StopVolt(volt))
    }

    /// Ends the plugin and deletes its folder.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn remove_volt(&self, volt: VoltMetadata) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::RemoveVolt(volt))
    }

    /// Ends the plugin and starts it again.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn reload_volt(&self, volt: VoltMetadata) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::ReloadVolt(volt))
    }

    /// Starts a plugin that was disabled.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn enable_volt(&self, volt: VoltInfo) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::EnableVolt(volt))
    }

    pub(crate) fn dap_loaded(&self, dap_rpc: DapRpcHandler) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::DapLoaded(dap_rpc))
    }

    /// Starts a debugger.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn dap_start(
        &self,
        config: RunDebugConfig,
        breakpoints: HashMap<PathBuf, Vec<SourceBreakpoint>>,
    ) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::DapStart {
            config,
            breakpoints,
        })
    }

    /// Tells the debugger which process runs in the terminal it has asked for.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn dap_process_id(
        &self,
        dap_id: DapId,
        process_id: Option<u32>,
        term_id: TermId,
    ) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::DapProcessId {
            dap_id,
            process_id,
            term_id,
        })
    }

    /// Lets the debugged thread go on.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn dap_continue(&self, dap_id: DapId, thread_id: ThreadId) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::DapContinue {
            dap_id,
            thread_id,
        })
    }

    /// Stops the debugged thread where it is.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn dap_pause(&self, dap_id: DapId, thread_id: ThreadId) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::DapPause {
            dap_id,
            thread_id,
        })
    }

    /// Goes to the next line of the function.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn dap_step_over(&self, dap_id: DapId, thread_id: ThreadId) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::DapStepOver {
            dap_id,
            thread_id,
        })
    }

    /// Goes into the call on the line.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn dap_step_into(&self, dap_id: DapId, thread_id: ThreadId) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::DapStepInto {
            dap_id,
            thread_id,
        })
    }

    /// Goes on to the end of the function.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn dap_step_out(&self, dap_id: DapId, thread_id: ThreadId) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::DapStepOut {
            dap_id,
            thread_id,
        })
    }

    /// Ends the debugged program.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn dap_stop(&self, dap_id: DapId) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::DapStop { dap_id })
    }

    /// Ends the debugger.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn dap_disconnect(&self, dap_id: DapId) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::DapDisconnect {
            dap_id,
        })
    }

    /// Starts the debugged program anew.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn dap_restart(
        &self,
        dap_id: DapId,
        breakpoints: HashMap<PathBuf, Vec<SourceBreakpoint>>,
    ) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::DapRestart {
            dap_id,
            breakpoints,
        })
    }

    /// Gives the file these breakpoints in place of those before.
    ///
    /// # Errors
    ///
    /// Fails when the loop of the plugins has ended.
    pub fn dap_set_breakpoints(
        &self,
        dap_id: DapId,
        path: PathBuf,
        breakpoints: Vec<SourceBreakpoint>,
    ) -> Result<()> {
        self.catalog_notification(PluginCatalogNotification::DapSetBreakpoints {
            dap_id,
            path,
            breakpoints,
        })
    }

    pub fn dap_variable(
        &self,
        dap_id: DapId,
        reference: usize,
        f: impl FnOnce(Result<Vec<dap_types::Variable>, RpcError>) + Send + 'static,
    ) {
        if let Err(err) = self.plugin_tx.send(PluginCatalogRpc::DapVariable {
            dap_id,
            reference,
            f: Box::new(f),
        }) {
            tracing::error!("{:?}", err);
        }
    }

    pub fn dap_get_scopes(
        &self,
        dap_id: DapId,
        frame_id: usize,
        f: impl FnOnce(
            Result<Vec<(dap_types::Scope, Vec<dap_types::Variable>)>, RpcError>,
        ) + Send
        + 'static,
    ) {
        if let Err(err) = self.plugin_tx.send(PluginCatalogRpc::DapGetScopes {
            dap_id,
            frame_id,
            f: Box::new(f),
        }) {
            tracing::error!("{:?}", err);
        }
    }

    pub(crate) fn register_debugger_type(
        &self,
        debugger_type: String,
        program: String,
        args: Option<Vec<String>>,
    ) {
        if let Err(err) = self.catalog_notification(
            PluginCatalogNotification::RegisterDebuggerType {
                debugger_type,
                program,
                args,
            },
        ) {
            tracing::error!("{:?}", err);
        }
    }
}

/// The URI of the file at `path` for a plugin or server, or `None`, which is logged, for a path
/// that is not absolute: the proxy only has files with a full path, so that is a bug of Lapce.
fn file_uri(path: &Path) -> Option<Url> {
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
pub(crate) fn workspace_uri(workspace: &Path) -> Option<Url> {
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

pub(crate) fn volt_icon(volt: &VoltMetadata) -> Option<Vec<u8>> {
    let dir = volt.dir.as_ref()?;
    let icon = dir.join(volt.icon.as_ref()?);
    match std::fs::read(&icon) {
        Ok(icon) => Some(icon),
        Err(err) => {
            tracing::warn!(
                "the icon {icon:?} of the plugin {} could not be read: {err:#}",
                volt.id()
            );
            None
        }
    }
}

/// The environment variable that names a test's own registry.
#[cfg(any(test, feature = "test-support"))]
pub const TEST_REGISTRY: &str = "LAPCE_TEST_REGISTRY";

fn registry() -> String {
    #[cfg(any(test, feature = "test-support"))]
    if let Ok(registry) = std::env::var(TEST_REGISTRY) {
        return registry;
    }
    "https://plugins.lapce.dev".to_string()
}

/// Gives what installs or updates the theme `volt`, for a thread of its own. That gives `None` if
/// the theme was uninstalled since, or is being installed once more.
pub fn install_theme(
    volt: VoltInfo,
    environment: Environment,
) -> impl FnOnce() -> Result<Option<VoltMetadata>> + Send {
    let id = volt.id();
    let word = say_of_theme(&id);
    move || {
        let fetched = FetchedVolt::fetch(&volt, &environment);
        let _alone = CHANGES_PLUGINS.lock();
        if LAST_WORDS.lock().get(&id) != Some(&word) {
            return Ok(None);
        }
        fetched?.put_in_place().map(Some)
    }
}

/// Gives what uninstalls the theme `volt`, for a thread of its own.
pub fn uninstall_theme(volt: VoltMetadata) -> impl FnOnce() -> Result<()> + Send {
    say_of_theme(&volt.id());
    move || {
        let _alone = CHANGES_PLUGINS.lock();
        remove_volt_folder(&volt)
    }
}

/// The number of the last install or uninstall of each theme, which do not go through the catalog.
static LAST_WORDS: LazyLock<Mutex<HashMap<VoltID, u64>>> =
    LazyLock::new(Default::default);

fn say_of_theme(id: &VoltID) -> u64 {
    let mut words = LAST_WORDS.lock();
    let word = words.entry(id.clone()).or_default();
    *word += 1;
    *word
}

/// A plugin from the registry that is whole, but not in its place yet. Dropped, it is gone.
pub struct FetchedVolt {
    pub id: VoltID,
    /// In the folder of plugins, since a rename stays on one volume. Its name begins with a dot,
    /// which no plugin's does.
    pub folder: TempDir,
}

impl FetchedVolt {
    fn fetch(volt: &VoltInfo, environment: &Environment) -> Result<Self> {
        let proxy = http_client::Proxy::of_user(|name| environment.text(name));
        let url = format!(
            "{}/api/v1/plugins/{}/{}/{}/download",
            registry(),
            volt.author,
            volt.name,
            volt.version
        );

        let resp = http_client::get_url(&url, None, proxy.as_ref())?;
        if !resp.status().is_success() {
            return Err(anyhow!("can't download plugin"));
        }

        // this is the s3 url
        let url = resp.text()?;

        let mut resp = http_client::get_url(&url, None, proxy.as_ref())?;
        if !resp.status().is_success() {
            return Err(anyhow!("can't download plugin"));
        }

        let is_zstd = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            == Some("application/zstd");

        let plugins = Directory::plugins_directory()?;
        remove_left_installs(&plugins);
        let fetched = Self {
            id: volt.id(),
            folder: tempfile::Builder::new()
                .prefix(FETCHED)
                .tempdir_in(plugins)?,
        };
        let new = fetched.new_folder();
        fs::create_dir(&new)?;
        if is_zstd {
            Archive::new(zstd::Decoder::new(&mut resp)?).unpack(&new)?;
        } else {
            Archive::new(GzDecoder::new(&mut resp)).unpack(&new)?;
        }
        load_volt(&new)?;
        Ok(fetched)
    }

    #[must_use]
    pub fn new_folder(&self) -> PathBuf {
        self.folder.path().join("new")
    }

    /// Takes the place of the version that is there, which has been stopped. If it cannot, that
    /// one stays as it is. The caller holds `CHANGES_PLUGINS`.
    ///
    /// # Errors
    ///
    /// Fails when the version that is there cannot be moved away or the new one cannot be moved in,
    /// and when its `volt.toml` cannot be read.
    pub fn put_in_place(self) -> Result<VoltMetadata> {
        let place = Directory::plugins_directory()?.join(self.id.to_string());
        let old = self.folder.path().join("old");
        // Of a link only the link is moved, and not the place where the plugin is developed.
        let is_there = place.symlink_metadata().is_ok();
        if is_there {
            try_for_five_seconds(|| fs::rename(&place, &old))?;
        }
        let new = self.new_folder();
        // What holds a folder for a moment, as a server that is still ending, is waited for.
        if let Err(err) = try_for_five_seconds(|| fs::rename(&new, &place)) {
            if is_there
                && let Err(back) = try_for_five_seconds(|| fs::rename(&old, &place))
            {
                // The error that is returned tells why the new version is not there.
                tracing::warn!(
                    "the old version of {} could not be put back to {place:?}: \
                     {back:#}",
                    self.id
                );
                let kept = self.folder.keep().join("old");
                return Err(not_put_back(&kept, &err));
            }
            return Err(err.into());
        }
        if let Err(err) = remove_installed(self.folder.path()) {
            tracing::error!("the old version of {} is left: {err}", self.id);
        }
        load_volt(&place)
    }
}

/// The place comes first, as the end of a long message is cut.
#[must_use]
pub fn not_put_back(kept: &Path, err: &std::io::Error) -> anyhow::Error {
    let kept = kept.display();
    anyhow!("the old version is in {kept}, and cannot be put back: {err}")
}

const FETCHED: &str = ".install-";

/// Removes what installs have left that a closed Lapce has cut short. One that is younger than a
/// day can still go on, in another window.
pub fn remove_left_installs(plugins: &Path) {
    const DAY: Duration = Duration::from_hours(24);
    let entries = match plugins.read_dir() {
        Ok(entries) => entries,
        // No plugin was installed yet, so nothing is left.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
        Err(err) => {
            tracing::warn!(
                "the folder of plugins {plugins:?} could not be read, what \
                 installs have left in it stays: {err:#}"
            );
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                tracing::warn!(
                    "an entry of the folder of plugins {plugins:?} could not be \
                     read and is skipped: {err:#}"
                );
                continue;
            }
        };
        // One whose age cannot be told is left, as a young one is.
        let is_old = || {
            let changed = entry.metadata().ok()?.modified().ok()?;
            Some(changed.elapsed().ok()? > DAY)
        };
        // The version from before, which could not be put back, is nowhere else.
        let has_both = ["old", "new"]
            .iter()
            .all(|name| entry.path().join(name).symlink_metadata().is_ok());
        if entry.file_name().to_string_lossy().starts_with(FETCHED)
            && !has_both
            && is_old() == Some(true)
            && let Err(err) = fs::remove_dir_all(entry.path())
        {
            tracing::warn!(
                "what an install has left in {} could not be removed: {err:#}",
                entry.path().display()
            );
        }
    }
}

/// Held by who changes what is in the folder of plugins.
static CHANGES_PLUGINS: Mutex<()> = Mutex::new(());

/// Uninstalls `volt`, which has been stopped, from its `installed` folder, and tells how that went.
fn remove_volt(
    core_rpc: &CoreRpcHandler,
    volt: &VoltMetadata,
    installed: Option<PathBuf>,
) -> bool {
    let _alone = CHANGES_PLUGINS.lock();
    let removed = installed.map_or(Ok(()), |installed| remove_installed(&installed));
    match &removed {
        Ok(()) => core_rpc.volt_removed(volt.info(), false),
        Err(err) => tell_not_uninstalled(core_rpc, volt, err),
    }
    removed.is_ok()
}

fn tell_not_uninstalled(
    core_rpc: &CoreRpcHandler,
    volt: &VoltMetadata,
    err: &impl std::fmt::Display,
) {
    core_rpc.show_error(
        "Uninstall Plugin",
        format!("Could not uninstall {}: {err}", volt.display_name),
    );
}

/// Removes what Lapce has installed of `volt`, and nothing outside the folder of plugins.
fn remove_volt_folder(volt: &VoltMetadata) -> Result<()> {
    if let Some(installed) = installed_folder(volt)? {
        remove_installed(&installed)?;
    }
    Ok(())
}

/// The entry of the folder of plugins that `volt` is, `None` if its folder is gone already. An
/// error for a plugin that Lapce did not install.
fn installed_folder(volt: &VoltMetadata) -> Result<Option<PathBuf>> {
    let folder = volt.dir.as_ref().ok_or(anyhow!("it has no folder"))?;
    if !folder.exists() {
        return Ok(None);
    }
    // `folder` is where links lead to, which can be the place where a plugin is developed.
    Directory::plugins_directory()?
        .read_dir()?
        .filter_map(|entry| match entry {
            Ok(entry) => Some(entry.path()),
            Err(err) => {
                tracing::warn!(
                    "an entry of the folder of plugins could not be read and is \
                     skipped: {err:#}"
                );
                None
            }
        })
        // An entry that leads nowhere, as a broken link, is not the plugin's folder.
        .find(|path| path.canonicalize().is_ok_and(|path| path == *folder))
        .map(Some)
        .ok_or_else(|| {
            anyhow!("Aigent did not install it, it is in {}", folder.display())
        })
}

/// Removes `installed` from the folder of plugins, if it is there. Of a link only the link goes.
fn remove_installed(installed: &Path) -> std::io::Result<()> {
    try_for_five_seconds(|| match fs::remove_dir_all(installed) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        done => done,
    })
}

/// A change of a folder that something holds for a moment, as a server that is still ending.
fn try_for_five_seconds(
    change: impl Fn() -> std::io::Result<()>,
) -> std::io::Result<()> {
    // Only the error of the last try is returned: the earlier ones are why it tries again.
    for _ in 0..10 {
        if change().is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(500));
    }
    change()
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

#[expect(
    clippy::too_many_lines,
    reason = "it is a table of what Aigent can do, as the protocol wants it"
)]
fn client_capabilities() -> ClientCapabilities {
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
    use rpc::{core::CoreRpcHandler, proxy::ProxyRpcHandler};

    use super::PluginCatalogRpcHandler;

    /// A path without a URI is answered with an error, and no plugin is asked: the catalog's
    /// queue stays empty.
    #[test]
    fn a_request_about_a_path_that_is_not_absolute_is_answered_with_an_error() {
        let catalog = PluginCatalogRpcHandler::new(
            CoreRpcHandler::new(),
            ProxyRpcHandler::new(),
            Environment::inherited(),
        );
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
