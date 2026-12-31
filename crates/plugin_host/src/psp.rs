use std::{
    borrow::Cow,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    thread,
    time::Instant,
};

use anyhow::{Result, anyhow};
use crossbeam_channel::{Receiver, Sender};
use dyn_clone::DynClone;
use encoding::offset_utf16_to_utf8;
use floem_editor_core::buffer::rope_text::{RopeText, RopeTextRef};
use floem_rope::Rope;
use jsonrpc_lite::{Id, JsonRpc, Params};
use lsp_types::{
    ApplyWorkspaceEditParams, CancelParams, CodeActionProviderCapability,
    DidChangeTextDocumentParams, DidSaveTextDocumentParams, DocumentSelector,
    FoldingRangeProviderCapability, HoverProviderCapability,
    ImplementationProviderCapability, InitializeResult, LogMessageParams,
    MessageType, OneOf, ProgressParams, PublishDiagnosticsParams, Registration,
    RegistrationParams, SemanticTokens, SemanticTokensLegend,
    SemanticTokensServerCapabilities, ServerCapabilities, ShowMessageParams,
    TextDocumentIdentifier, TextDocumentSaveRegistrationOptions,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextDocumentSyncSaveOptions,
    TypeDefinitionProviderCapability,
    notification::{
        Cancel, DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument,
        DidSaveTextDocument, Initialized, LogMessage, Notification, Progress,
        PublishDiagnostics, ShowMessage,
    },
    request::{
        ApplyWorkspaceEdit, CallHierarchyIncomingCalls, CallHierarchyPrepare,
        CodeActionRequest, CodeActionResolveRequest, CodeLensRequest,
        CodeLensResolve, Completion, DocumentHighlightRequest,
        DocumentSymbolRequest, ExecuteCommand, FoldingRangeRequest, Formatting,
        GotoDefinition, GotoImplementation, GotoTypeDefinition, HoverRequest,
        Initialize, InlayHintRefreshRequest, InlayHintRequest,
        InlineCompletionRequest, PrepareRenameRequest, RangeFormatting, References,
        RegisterCapability, Rename, ResolveCompletionItem, SelectionRangeRequest,
        SemanticTokensFullRequest, SemanticTokensRefresh, Shutdown,
        SignatureHelpRequest, WorkDoneProgressCreate, WorkspaceSymbolRequest,
    },
};
use parking_lot::Mutex;
use psp_types::{
    ExecuteProcess, ExecuteProcessParams, ExecuteProcessResult,
    RegisterDebuggerType, Request, SendLspNotification, SendLspNotificationParams,
    SendLspRequest, SendLspRequestParams, SendLspRequestResult, StartLspServer,
    StartLspServerParams, StartLspServerResult,
};
use rpc::{
    RequestId, RpcError,
    core::{CoreRpcHandler, ServerStatusParams},
    plugin::{PluginId, VoltID},
    proxy::Abilities,
    style::{LineStyle, Style},
};
use serde::Serialize;
use serde_json::Value;

use super::{
    PluginCatalogRpcHandler,
    abilities::abilities,
    document_change::DocumentChange,
    lsp::{DocumentFilter, LspClient},
    wasi::reason,
};

pub enum ResponseHandler<Resp, Error> {
    Chan(Sender<Result<Resp, Error>>),
    Callback(Box<dyn RpcCallback<Resp, Error>>),
}

impl<Resp, Error> ResponseHandler<Resp, Error> {
    pub(crate) fn invoke(self, result: Result<Resp, Error>) {
        match self {
            ResponseHandler::Chan(tx) => {
                if let Err(err) = tx.send(result) {
                    tracing::error!("{:?}", err);
                }
            }
            ResponseHandler::Callback(f) => f.call(result),
        }
    }
}

pub trait CloneableCallback<Resp, Error>:
    FnOnce(PluginId, Result<Resp, Error>) + Send + DynClone
{
}

impl<Resp, Error, F: Send + FnOnce(PluginId, Result<Resp, Error>) + DynClone>
    CloneableCallback<Resp, Error> for F
{
}

pub trait RpcCallback<Resp, Error>: Send {
    fn call(self: Box<Self>, result: Result<Resp, Error>);
}

impl<Resp, Error, F: Send + FnOnce(Result<Resp, Error>)> RpcCallback<Resp, Error>
    for F
{
    fn call(self: Box<F>, result: Result<Resp, Error>) {
        (*self)(result);
    }
}

/// The answer to a request of a plugin or server that Lapce has no handler for.
const REQUEST_NOT_SUPPORTED: &str = "request not supported";

/// Logs the error a plugin or server request ended with, at the level its cause has.
///
/// Nobody being there to answer is how Lapce runs without plugins, and a server that does
/// not answer a method is that server's choice: neither is a failure, so they are DEBUG.
/// A request that ended because its server stopped is a consequence of that stop, which is
/// reported where it happens: WARN. Everything else is an error.
pub(crate) fn log_request_error(err: &RpcError) {
    match err.message.as_str() {
        RpcError::NO_PLUGIN | RpcError::NOT_CAPABLE => tracing::debug!("{:?}", err),
        RpcError::HAS_STOPPED => tracing::warn!("{:?}", err),
        _ => tracing::error!("{:?}", err),
    }
}

/// Why a server that has started did not get to its answer to `initialize`.
pub(crate) const STOPPED_EARLY: &str = "it stopped before it was ready";

#[expect(
    clippy::large_enum_variant,
    reason = "it is made once and moved a few times, a box would be one more allocation for each"
)]
pub enum PluginHandlerNotification {
    Initialize,
    InitializeResult(InitializeResult),
    Shutdown,

    SpawnedPluginLoaded { plugin_id: PluginId },
    SpawnedPluginFailed { plugin_id: PluginId, why: String },
}

#[expect(
    clippy::large_enum_variant,
    reason = "it is made once and moved a few times, a box would be one more allocation for each"
)]
pub enum PluginServerRpc {
    Shutdown,
    Handler(PluginHandlerNotification),
    ServerRequest {
        id: Id,
        /// See [`PluginCatalogRpcHandler::for_request`].
        asked_by: Option<RequestId>,
        method: Cow<'static, str>,
        params: Params,
        language_id: Option<String>,
        path: Option<PathBuf>,
        rh: ResponseHandler<Value, RpcError>,
    },
    /// Nobody waits any more for what this request of the app has asked.
    Cancel(RequestId),
    ServerNotification {
        method: Cow<'static, str>,
        params: Params,
        language_id: Option<String>,
        path: Option<PathBuf>,
    },
    HostRequest {
        id: Id,
        method: String,
        params: Params,
        resp: ResponseSender,
    },
    HostNotification {
        method: String,
        params: Params,
        from: String,
    },
    DidSaveTextDocument {
        language_id: String,
        path: PathBuf,
        text_document: TextDocumentIdentifier,
        text: Rope,
    },
    DidChangeTextDocument(Arc<DocumentChange>),
    FormatSemanticTokens {
        tokens: SemanticTokens,
        text: Rope,
        f: Box<dyn RpcCallback<Vec<LineStyle>, RpcError>>,
    },
}

#[derive(Clone)]
pub struct PluginServerRpcHandler {
    pub spawned_by: Option<PluginId>,
    pub plugin_id: PluginId,
    pub volt_id: VoltID,
    rpc_tx: Sender<PluginServerRpc>,
    rpc_rx: Receiver<PluginServerRpc>,
    /// Set once the main loop has ended.
    ended: Arc<AtomicBool>,
    io_tx: Sender<JsonRpc>,
    /// Set once nothing takes what `io_tx` is given.
    io_ended: Arc<AtomicBool>,
    /// Set when Lapce asked the plugin or server to stop, so that its end is no surprise.
    stop_asked: Arc<AtomicBool>,
    /// Told once the request `shutdown` is answered, or nobody is there to answer it.
    let_go: (Sender<()>, Receiver<()>),
    id: Arc<AtomicI64>,
    server_pending: Arc<Mutex<HashMap<Id, PendingRequest>>>,
    /// Set once the plugin or server has said what it can do. Before that it cannot be told of files.
    initialized: Arc<AtomicBool>,
    /// The files that a language server is for and what it can be asked for, set once it runs.
    serves: Arc<OnceLock<(Arc<Vec<DocumentFilter>>, Abilities)>>,
}

/// A request that the plugin or server has not answered yet.
struct PendingRequest {
    asked_by: Option<RequestId>,
    method: String,
    sent: Instant,
    handler: ResponseHandler<Value, RpcError>,
}

#[derive(Clone)]
pub struct ResponseSender {
    tx: Sender<Result<Value, RpcError>>,
}
impl ResponseSender {
    #[must_use]
    pub fn new(tx: Sender<Result<Value, RpcError>>) -> Self {
        Self { tx }
    }

    pub fn send(&self, result: impl Serialize) {
        let result = serde_json::to_value(result).map_err(|e| RpcError {
            code: 0,
            message: e.to_string(),
        });
        if let Err(err) = self.tx.send(result) {
            tracing::error!("{:?}", err);
        }
    }

    pub(crate) fn send_null(&self) {
        if let Err(err) = self.tx.send(Ok(Value::Null)) {
            tracing::error!("{:?}", err);
        }
    }

    pub(crate) fn send_err(&self, code: i64, message: impl Into<String>) {
        if let Err(err) = self.tx.send(Err(RpcError {
            code,
            message: message.into(),
        })) {
            tracing::error!("{:?}", err);
        }
    }
}

pub trait PluginServerHandler {
    fn document_supported(
        &mut self,
        language_id: Option<&str>,
        path: Option<&Path>,
    ) -> bool;
    fn method_registered(&mut self, method: &str) -> bool;
    fn handle_host_notification(
        &mut self,
        method: String,
        params: Params,
        from: String,
    );
    fn handle_host_request(
        &mut self,
        id: Id,
        method: String,
        params: Params,
        chan: ResponseSender,
    );
    fn handle_handler_notification(
        &mut self,
        notification: PluginHandlerNotification,
    );
    fn handle_did_save_text_document(
        &self,
        language_id: String,
        path: PathBuf,
        text_document: TextDocumentIdentifier,
        text: Rope,
    );
    fn handle_did_change_text_document(&mut self, change: &DocumentChange);
    fn format_semantic_tokens(
        &self,
        tokens: SemanticTokens,
        text: Rope,
        f: Box<dyn RpcCallback<Vec<LineStyle>, RpcError>>,
    );
}

impl PluginServerRpcHandler {
    pub fn new(
        volt_id: VoltID,
        spawned_by: Option<PluginId>,
        plugin_id: Option<PluginId>,
        io_tx: Sender<JsonRpc>,
    ) -> Self {
        let (rpc_tx, rpc_rx) = crossbeam_channel::unbounded();

        let rpc = Self {
            spawned_by,
            volt_id,
            plugin_id: plugin_id.unwrap_or_else(PluginId::next),
            rpc_tx,
            rpc_rx,
            ended: Arc::new(AtomicBool::new(false)),
            io_tx,
            io_ended: Arc::new(AtomicBool::new(false)),
            stop_asked: Arc::new(AtomicBool::new(false)),
            let_go: crossbeam_channel::bounded(1),
            id: Arc::new(AtomicI64::new(0)),
            server_pending: Arc::new(Mutex::new(HashMap::new())),
            initialized: Arc::new(AtomicBool::new(false)),
            serves: Arc::new(OnceLock::new()),
        };

        rpc.initialize();
        rpc
    }

    fn initialize(&self) {
        self.handle_rpc(PluginServerRpc::Handler(
            PluginHandlerNotification::Initialize,
        ));
    }

    fn send_server_request(
        &self,
        id: Id,
        asked_by: Option<RequestId>,
        method: &str,
        params: Params,
        handler: ResponseHandler<Value, RpcError>,
    ) {
        {
            let request = PendingRequest {
                asked_by,
                method: method.to_string(),
                sent: Instant::now(),
                handler,
            };
            self.server_pending.lock().insert(id.clone(), request);
        }
        let msg = JsonRpc::request_with_params(id, method, params);
        self.send_server_rpc(msg);
        // The end can have come before the request was pending.
        if self.io_ended.load(Ordering::SeqCst) {
            self.end_pending();
        }
    }

    /// Tells that the plugin takes no more messages. Whoever waits for its answer to a request,
    /// or sends one from now on, is given an error.
    pub(crate) fn end_io(&self) {
        self.io_ended.store(true, Ordering::SeqCst);
        self.end_pending();
    }

    fn end_pending(&self) {
        let pending = std::mem::take(&mut *self.server_pending.lock());
        for PendingRequest { handler, .. } in pending.into_values() {
            handler.invoke(Err(RpcError {
                code: 0,
                message: RpcError::HAS_STOPPED.to_string(),
            }));
        }
    }

    /// Tells the server that nobody waits for these answers. It can send them all the same.
    fn cancel(&self, asked_by: RequestId) {
        let given_up: Vec<_> = self
            .server_pending
            .lock()
            .extract_if(|_, pending| pending.asked_by == Some(asked_by))
            .collect();
        for (id, PendingRequest { handler, .. }) in given_up {
            let params = serde_json::json!({ "id": id });
            self.send_server_notification(Cancel::METHOD, Params::from(params));
            handler.invoke(Err(RpcError::cancelled()));
        }
    }

    pub(crate) fn set_initialized(&self) {
        self.initialized.store(true, Ordering::SeqCst);
    }

    pub(crate) fn is_initialized(&self) -> bool {
        self.initialized.load(Ordering::SeqCst)
    }

    /// Says what the server is for. Once, before the catalog has it.
    pub(crate) fn set_serves(
        &self,
        files: Arc<Vec<DocumentFilter>>,
        abilities: Abilities,
    ) {
        if self.serves.set((files, abilities)).is_err() {
            tracing::error!("{} has started twice", self.volt_id);
        }
    }

    /// `None` when it is no language server or not for that file.
    pub(crate) fn abilities_for(
        &self,
        language_id: &str,
        path: &Path,
    ) -> Option<&Abilities> {
        let (files, abilities) = self.serves.get()?;
        is_for(files, Some(language_id), Some(path)).then_some(abilities)
    }

    /// Answers a request of the server that was left open.
    pub(crate) fn answer_later(&self, id: Id, answer: &Value) {
        self.send_server_rpc(JsonRpc::success(id, answer));
    }

    fn send_server_notification(&self, method: &str, params: Params) {
        let msg = JsonRpc::notification_with_params(method, params);
        self.send_server_rpc(msg);
    }

    fn send_server_rpc(&self, msg: JsonRpc) {
        if self.io_ended.load(Ordering::SeqCst) {
            return;
        }
        if let Err(err) = self.io_tx.send(msg) {
            tracing::error!("{:?}", err);
        }
    }

    pub(crate) fn handle_rpc(&self, rpc: PluginServerRpc) {
        if let Err(err) = self.rpc_tx.send(rpc) {
            tracing::error!("{:?}", err);
        }
        if self.ended.load(Ordering::SeqCst) {
            self.drop_queued();
        }
    }

    /// What waits for a main loop.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn queued(&self) -> Vec<PluginServerRpc> {
        self.rpc_rx.try_iter().collect()
    }

    /// Drops what no main loop will take any more. What waits for an answer to it then ends.
    fn drop_queued(&self) {
        while self.rpc_rx.try_recv().is_ok() {}
    }

    /// Send a notification.\
    /// The callback is called when the function is actually sent.
    pub(crate) fn server_notification<P: Serialize>(
        &self,
        method: impl Into<Cow<'static, str>>,
        params: P,
        language_id: Option<String>,
        path: Option<PathBuf>,
        check: bool,
    ) {
        let params = Params::from(
            serde_json::to_value(params)
                .expect("the parameters of the protocol are plain data"),
        );
        let method = method.into();

        if check {
            self.handle_rpc(PluginServerRpc::ServerNotification {
                method,
                params,
                language_id,
                path,
            });
        } else {
            self.send_server_notification(&method, params);
        }
    }

    /// Make a request to plugin/language server and get the response.
    ///
    /// When check is true, the request will be in the handler mainloop to
    /// do checks like if the server has the capability of the request.
    ///
    /// When check is false, the request will be sent out straight away.
    pub(crate) fn server_request<P: Serialize>(
        &self,
        method: impl Into<Cow<'static, str>>,
        params: P,
        language_id: Option<String>,
        path: Option<PathBuf>,
        check: bool,
    ) -> Result<Value, RpcError> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.server_request_common(
            method.into(),
            params,
            language_id,
            path,
            check,
            None,
            ResponseHandler::Chan(tx),
        );
        // The handler was dropped without an answer, as the main loop does with what is
        // queued when it ends: the error tells the caller, who logs it.
        rx.recv().unwrap_or_else(|_| {
            Err(RpcError {
                code: 0,
                message: "io error".to_string(),
            })
        })
    }

    pub(crate) fn server_request_async<P: Serialize>(
        &self,
        method: impl Into<Cow<'static, str>>,
        params: P,
        language_id: Option<String>,
        path: Option<PathBuf>,
        check: bool,
        f: impl RpcCallback<Value, RpcError> + 'static,
    ) {
        self.server_request_common(
            method.into(),
            params,
            language_id,
            path,
            check,
            None,
            ResponseHandler::Callback(Box::new(f)),
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    pub(crate) fn server_request_common<P: Serialize>(
        &self,
        method: Cow<'static, str>,
        params: P,
        language_id: Option<String>,
        path: Option<PathBuf>,
        check: bool,
        asked_by: Option<RequestId>,
        rh: ResponseHandler<Value, RpcError>,
    ) {
        let id = self.id.fetch_add(1, Ordering::Relaxed);
        let params = Params::from(
            serde_json::to_value(params)
                .expect("the parameters of the protocol are plain data"),
        );
        if check {
            self.handle_rpc(PluginServerRpc::ServerRequest {
                id: Id::Num(id),
                asked_by,
                method,
                params,
                language_id,
                path,
                rh,
            });
        } else {
            let id = Id::Num(id);
            self.send_server_request(id, asked_by, &method, params, rh);
        }
    }

    pub(crate) fn handle_server_response(
        &self,
        id: &Id,
        result: Result<Value, RpcError>,
        size: usize,
    ) {
        if let Some(pending) = { self.server_pending.lock().remove(id) } {
            tracing::debug!(
                "{} answered {} in {} ms, {size} bytes",
                self.volt_id,
                pending.method,
                pending.sent.elapsed().as_millis()
            );
            pending.handler.invoke(result);
        } else {
            // Whoever asked was given an error when the I/O ended, or nobody asked.
            tracing::debug!(
                "{} answered the request {id:?}, which nobody waits for",
                self.volt_id
            );
        }
    }

    /// Whether Lapce asked the plugin or server to stop, with [`Self::shutdown`].
    pub(crate) fn stop_was_asked(&self) -> bool {
        self.stop_asked.load(Ordering::SeqCst)
    }

    /// The same for a thread that must not keep this handler.
    pub(crate) fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop_asked.clone()
    }

    /// Marks the stop that follows as asked for by Lapce, so that it is not logged as a failure.
    /// For what makes the server exit before [`Self::shutdown`] is called.
    pub(crate) fn stop_is_asked(&self) {
        self.stop_asked.store(true, Ordering::SeqCst);
    }

    /// Waits for the answer to the request `shutdown`. Returns whether it has come by `end`, or
    /// nobody is there to give it.
    pub(crate) fn is_let_go(&self, end: Instant) -> bool {
        self.let_go.1.recv_deadline(end).is_ok()
    }

    /// Asks the plugin or server to stop, which its main loop then sees to.
    pub fn shutdown(&self) {
        self.stop_is_asked();
        // The thread of a plugin ends at it, or it would wait for the next message. A language server
        // answers it.
        let let_go = self.let_go.0.clone();
        self.server_request_async(
            Shutdown::METHOD,
            Value::Null,
            None,
            None,
            false,
            move |_| {
                if let_go.try_send(()).is_err() {
                    tracing::trace!("it was asked to stop twice");
                }
            },
        );
        // to end the process of a language server
        self.handle_rpc(PluginServerRpc::Handler(
            PluginHandlerNotification::Shutdown,
        ));
        // to end PluginServerRpcHandler::mainloop
        self.handle_rpc(PluginServerRpc::Shutdown);
    }

    pub fn mainloop<H>(&self, handler: &mut H)
    where
        H: PluginServerHandler,
    {
        for msg in &self.rpc_rx {
            match msg {
                PluginServerRpc::Cancel(asked_by) => self.cancel(asked_by),
                PluginServerRpc::ServerRequest {
                    id,
                    asked_by,
                    method,
                    params,
                    language_id,
                    path,
                    rh,
                } => {
                    if handler
                        .document_supported(language_id.as_deref(), path.as_deref())
                        && handler.method_registered(&method)
                    {
                        self.send_server_request(id, asked_by, &method, params, rh);
                    } else {
                        rh.invoke(Err(RpcError {
                            code: 0,
                            message: RpcError::NOT_CAPABLE.to_string(),
                        }));
                    }
                }
                PluginServerRpc::ServerNotification {
                    method,
                    params,
                    language_id,
                    path,
                } => {
                    if handler
                        .document_supported(language_id.as_deref(), path.as_deref())
                        && handler.method_registered(&method)
                    {
                        self.send_server_notification(&method, params);
                    }
                }
                PluginServerRpc::HostRequest {
                    id,
                    method,
                    params,
                    resp,
                } => {
                    handler.handle_host_request(id, method, params, resp);
                }
                PluginServerRpc::HostNotification {
                    method,
                    params,
                    from,
                } => {
                    handler.handle_host_notification(method, params, from);
                }
                PluginServerRpc::DidSaveTextDocument {
                    language_id,
                    path,
                    text_document,
                    text,
                } => {
                    handler.handle_did_save_text_document(
                        language_id,
                        path,
                        text_document,
                        text,
                    );
                }
                PluginServerRpc::DidChangeTextDocument(change) => {
                    handler.handle_did_change_text_document(&change);
                }
                PluginServerRpc::FormatSemanticTokens { tokens, text, f } => {
                    handler.format_semantic_tokens(tokens, text, f);
                }
                PluginServerRpc::Handler(notification) => {
                    handler.handle_handler_notification(notification);
                }
                PluginServerRpc::Shutdown => {
                    self.ended.store(true, Ordering::SeqCst);
                    self.drop_queued();
                    return;
                }
            }
        }
    }
}

pub(crate) fn handle_plugin_server_message(
    server_rpc: &PluginServerRpcHandler,
    message: &str,
    from: &str,
) -> Option<JsonRpc> {
    // Only this much of it: the text of a file must not get to the log.
    let size = message.len();
    let parsed = JsonRpc::parse(message);
    if let Ok(value) = &parsed
        && let Some(method) = value.get_method()
        && method != Progress::METHOD
    {
        tracing::debug!("{from} sent {method}, {size} bytes");
    }
    match parsed {
        Ok(value @ JsonRpc::Request(_)) => {
            let (tx, rx) = crossbeam_channel::bounded(1);
            let id = value.get_id().expect("a request has an id");
            let rpc = PluginServerRpc::HostRequest {
                id: id.clone(),
                method: value
                    .get_method()
                    .expect("a request has a method")
                    .to_string(),
                params: value.get_params().unwrap_or(Params::None(())),
                resp: ResponseSender::new(tx),
            };
            server_rpc.handle_rpc(rpc);
            // A host that shuts down drops the requests it has not answered.
            let result = rx.recv().ok()?;
            let resp = match result {
                Ok(v) => JsonRpc::success(id, &v),
                Err(e) => JsonRpc::error(
                    id,
                    jsonrpc_lite::Error {
                        code: e.code,
                        message: e.message,
                        data: None,
                    },
                ),
            };
            Some(resp)
        }
        Ok(value @ JsonRpc::Notification(_)) => {
            let rpc = PluginServerRpc::HostNotification {
                method: value
                    .get_method()
                    .expect("a notification has a method")
                    .to_string(),
                params: value.get_params().unwrap_or(Params::None(())),
                from: from.to_string(),
            };
            server_rpc.handle_rpc(rpc);
            None
        }
        Ok(value @ JsonRpc::Success(_)) => {
            let result = value.get_result().expect("a success has a result").clone();
            let id = value.get_id().expect("a success has an id");
            server_rpc.handle_server_response(&id, Ok(result), size);
            None
        }
        Ok(value @ JsonRpc::Error(_)) => {
            let error = value.get_error().expect("an error has its error");
            server_rpc.handle_server_response(
                &value.get_id().expect("an error has an id"),
                Err(RpcError {
                    code: error.code,
                    message: without_message(&error.message).into_owned(),
                }),
                size,
            );
            None
        }
        Err(err) => {
            tracing::warn!(
                "a message of {from} with {size} bytes is not JSON-RPC and is \
                 dropped: {err:#}"
            );
            None
        }
    }
}

/// What a server says of itself, for the log. Some write the message that they were given into it,
/// and that can hold the text of a file: then only its size is left.
pub(crate) fn without_message(text: &str) -> Cow<'_, str> {
    // Quoted they are names of a message, alone they can be a part of a sentence or of a method.
    const PARTS: [&str; 3] = ["jsonrpc", "textDocument", "contentChanges"];
    let has_message = PARTS.iter().any(|part| {
        text.match_indices(part).any(|(at, _)| {
            let after = &text[at + part.len()..];
            after.starts_with('"') || after.starts_with("\\\"")
        })
    });
    if has_message {
        let size = text.len();
        Cow::Owned(format!("(a text of {size} bytes with a message in it)"))
    } else {
        Cow::Borrowed(text)
    }
}

/// Whether the server has the ability: it can say so by `true` or by the options of it.
fn is_on<T>(ability: Option<&OneOf<bool, T>>) -> bool {
    match ability {
        Some(OneOf::Left(is_on)) => *is_on,
        Some(OneOf::Right(_)) => true,
        None => false,
    }
}

/// Whether one of the filters lets the document through. One without a language goes to all.
fn is_for(
    filters: &[DocumentFilter],
    language_id: Option<&str>,
    path: Option<&Path>,
) -> bool {
    let Some(language_id) = language_id else {
        return true;
    };
    filters.iter().any(|filter| {
        let named = filter.language_id.as_deref();
        let pattern = filter.pattern.as_ref().zip(path);
        named.is_none_or(|named| named == language_id)
            && pattern.is_none_or(|(pattern, path)| pattern.is_match(path))
    })
}

struct SaveRegistration {
    include_text: bool,
    /// `None` for the files that the server serves.
    filters: Option<Vec<DocumentFilter>>,
}

#[derive(Default)]
struct ServerRegistrations {
    save: Option<SaveRegistration>,
}

pub struct PluginHostHandler {
    volt_id: VoltID,
    volt_display_name: String,
    pwd: Option<PathBuf>,
    pub(crate) workspace: Option<PathBuf>,
    document_selector: Arc<Vec<DocumentFilter>>,
    core_rpc: CoreRpcHandler,
    pub(crate) catalog_rpc: PluginCatalogRpcHandler,
    pub server_rpc: PluginServerRpcHandler,
    pub server_capabilities: ServerCapabilities,
    server_registrations: ServerRegistrations,

    /// Language servers that this plugin has spawned.\
    /// Note that these plugin ids could be 'dead' if the LSP died/exited.  
    spawned_lsp: HashMap<PluginId, SpawnedLspInfo>,
    /// Nothing is sent. The receiver's end tells the servers on their way to start that this
    /// handler is gone.
    ended: (Sender<()>, Receiver<()>),
}

impl PluginHostHandler {
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    pub fn new(
        workspace: Option<PathBuf>,
        pwd: Option<PathBuf>,
        volt_id: VoltID,
        volt_display_name: String,
        document_selector: &DocumentSelector,
        core_rpc: CoreRpcHandler,
        server_rpc: PluginServerRpcHandler,
        catalog_rpc: PluginCatalogRpcHandler,
    ) -> Self {
        let document_selector = document_selector
            .iter()
            .map(DocumentFilter::from_lsp_filter_loose)
            .collect();
        Self {
            pwd,
            workspace,
            volt_id,
            volt_display_name,
            document_selector: Arc::new(document_selector),
            core_rpc,
            catalog_rpc,
            server_rpc,
            server_capabilities: ServerCapabilities::default(),
            server_registrations: ServerRegistrations::default(),
            spawned_lsp: HashMap::new(),
            ended: crossbeam_channel::bounded(0),
        }
    }

    #[must_use]
    pub fn document_supported(
        &self,
        language_id: Option<&str>,
        path: Option<&Path>,
    ) -> bool {
        is_for(&self.document_selector, language_id, path)
    }

    /// Lets the app know what the server of this handler can be asked for.
    pub(crate) fn tell_abilities(&mut self) {
        let capabilities = self.server_capabilities.clone();
        let abilities =
            abilities(&capabilities, |method| self.method_registered(method));
        self.server_rpc
            .set_serves(self.document_selector.clone(), abilities);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each method of the protocol"
    )]
    pub fn method_registered(&mut self, method: &str) -> bool {
        match method {
            Initialize::METHOD | Initialized::METHOD => true,
            // `rust-analyzer` denies it and does it: only there an import comes from. Which items are
            // worth the question is up to who asks.
            Completion::METHOD | ResolveCompletionItem::METHOD => {
                self.server_capabilities.completion_provider.is_some()
            }
            DidOpenTextDocument::METHOD | DidCloseTextDocument::METHOD => {
                match &self.server_capabilities.text_document_sync {
                    Some(TextDocumentSyncCapability::Kind(kind)) => {
                        kind != &TextDocumentSyncKind::NONE
                    }
                    Some(TextDocumentSyncCapability::Options(options)) => options
                        .open_close
                        .or_else(|| {
                            options
                                .change
                                .map(|kind| kind != TextDocumentSyncKind::NONE)
                        })
                        .unwrap_or(false),
                    None => false,
                }
            }
            DidChangeTextDocument::METHOD => {
                match &self.server_capabilities.text_document_sync {
                    Some(TextDocumentSyncCapability::Kind(kind)) => {
                        kind != &TextDocumentSyncKind::NONE
                    }
                    Some(TextDocumentSyncCapability::Options(options)) => options
                        .change
                        .is_some_and(|kind| kind != TextDocumentSyncKind::NONE),
                    None => false,
                }
            }
            SignatureHelpRequest::METHOD => {
                self.server_capabilities.signature_help_provider.is_some()
            }
            HoverRequest::METHOD => self
                .server_capabilities
                .hover_provider
                .as_ref()
                .is_some_and(|c| match c {
                    HoverProviderCapability::Simple(is_capable) => *is_capable,
                    HoverProviderCapability::Options(_) => true,
                }),
            GotoDefinition::METHOD => self
                .server_capabilities
                .definition_provider
                .as_ref()
                .is_some_and(|d| match d {
                    OneOf::Left(is_capable) => *is_capable,
                    OneOf::Right(_) => true,
                }),
            GotoTypeDefinition::METHOD => {
                match &self.server_capabilities.type_definition_provider {
                    Some(TypeDefinitionProviderCapability::Simple(is_capable)) => {
                        *is_capable
                    }
                    Some(TypeDefinitionProviderCapability::Options(_)) => true,
                    None => false,
                }
            }
            References::METHOD => {
                is_on(self.server_capabilities.references_provider.as_ref())
            }
            GotoImplementation::METHOD => {
                match &self.server_capabilities.implementation_provider {
                    Some(ImplementationProviderCapability::Simple(is_capable)) => {
                        *is_capable
                    }
                    Some(ImplementationProviderCapability::Options(_)) => true,
                    None => false,
                }
            }
            FoldingRangeRequest::METHOD => self
                .server_capabilities
                .folding_range_provider
                .as_ref()
                .is_some_and(|r| match r {
                    FoldingRangeProviderCapability::Simple(support) => *support,
                    FoldingRangeProviderCapability::FoldingProvider(_)
                    | FoldingRangeProviderCapability::Options(_) => {
                        // todo
                        true
                    }
                }),
            CodeActionRequest::METHOD => self
                .server_capabilities
                .code_action_provider
                .as_ref()
                .is_some_and(|a| match a {
                    CodeActionProviderCapability::Simple(is_capable) => *is_capable,
                    CodeActionProviderCapability::Options(_) => true,
                }),
            Formatting::METHOD => is_on(
                self.server_capabilities
                    .document_formatting_provider
                    .as_ref(),
            ),
            RangeFormatting::METHOD => is_on(
                self.server_capabilities
                    .document_range_formatting_provider
                    .as_ref(),
            ),
            SemanticTokensFullRequest::METHOD => {
                self.server_capabilities.semantic_tokens_provider.is_some()
            }
            InlayHintRequest::METHOD => {
                is_on(self.server_capabilities.inlay_hint_provider.as_ref())
            }
            InlineCompletionRequest::METHOD => self
                .server_capabilities
                .inline_completion_provider
                .is_some(),
            DocumentSymbolRequest::METHOD => {
                is_on(self.server_capabilities.document_symbol_provider.as_ref())
            }
            WorkspaceSymbolRequest::METHOD => {
                is_on(self.server_capabilities.workspace_symbol_provider.as_ref())
            }
            PrepareRenameRequest::METHOD | Rename::METHOD => {
                is_on(self.server_capabilities.rename_provider.as_ref())
            }
            ExecuteCommand::METHOD => {
                self.server_capabilities.execute_command_provider.is_some()
            }
            SelectionRangeRequest::METHOD => {
                self.server_capabilities.selection_range_provider.is_some()
            }
            CodeActionResolveRequest::METHOD => {
                self.server_capabilities.code_action_provider.is_some()
            }
            CodeLensRequest::METHOD => {
                self.server_capabilities.code_lens_provider.is_some()
            }
            CodeLensResolve::METHOD => self
                .server_capabilities
                .code_lens_provider
                .as_ref()
                .and_then(|x| x.resolve_provider)
                .unwrap_or(false),
            CallHierarchyPrepare::METHOD | CallHierarchyIncomingCalls::METHOD => {
                self.server_capabilities.call_hierarchy_provider.is_some()
            }
            DocumentHighlightRequest::METHOD => is_on(
                self.server_capabilities
                    .document_highlight_provider
                    .as_ref(),
            ),
            _ => false,
        }
    }

    fn check_save_capability(&self, language_id: &str, path: &Path) -> (bool, bool) {
        let is_served = self.document_supported(Some(language_id), Some(path));
        if is_served {
            let (should_send, include_text) = self
                .server_capabilities
                .text_document_sync
                .as_ref()
                .and_then(|sync| match sync {
                    TextDocumentSyncCapability::Kind(_) => None,
                    TextDocumentSyncCapability::Options(options) => Some(options),
                })
                .and_then(|o| o.save.as_ref())
                .map_or((false, false), |o| match o {
                    TextDocumentSyncSaveOptions::Supported(is_supported) => {
                        (*is_supported, true)
                    }
                    TextDocumentSyncSaveOptions::SaveOptions(options) => {
                        (true, options.include_text.unwrap_or(false))
                    }
                });
            if should_send {
                return (true, include_text);
            }
        }

        if let Some(options) = self.server_registrations.save.as_ref() {
            let Some(filters) = &options.filters else {
                return (is_served, options.include_text && is_served);
            };
            for filter in filters {
                if (filter.language_id.is_none()
                    || filter.language_id.as_deref() == Some(language_id))
                    && filter.pattern.as_ref().is_none_or(|it| it.is_match(path))
                {
                    return (true, options.include_text);
                }
            }
        }

        (false, false)
    }

    fn register_capabilities(&mut self, registrations: Vec<Registration>) {
        for registration in registrations {
            let method = registration.method.clone();
            if let Err(err) = self.register_capability(registration) {
                tracing::warn!(
                    "{} registered the capability {method} in a way Aigent does \
                     not understand, it is ignored: {err:#}",
                    self.volt_id
                );
            }
        }
    }

    fn register_capability(&mut self, registration: Registration) -> Result<()> {
        match registration.method.as_str() {
            DidSaveTextDocument::METHOD => {
                let options = registration
                    .register_options
                    .ok_or_else(|| anyhow!("don't have options"))?;
                let options: TextDocumentSaveRegistrationOptions =
                    serde_json::from_value(options)?;
                self.server_registrations.save = Some(SaveRegistration {
                    include_text: options.include_text.unwrap_or(false),
                    filters: options
                        .text_document_registration_options
                        .document_selector
                        .map(|s| {
                            s.iter()
                                .map(DocumentFilter::from_lsp_filter_loose)
                                .collect()
                        }),
                });
            }
            _ => {
                // Servers register whatever they can do: most of it Lapce asks for
                // by the static capabilities, so this is no failure.
                tracing::debug!(
                    "{} registered the capability {}, which Aigent does not handle",
                    self.volt_id,
                    registration.method
                );
            }
        }
        Ok(())
    }

    pub fn handle_request(
        &mut self,
        id: Id,
        method: &str,
        params: Params,
        resp: &ResponseSender,
    ) {
        if method == ApplyWorkspaceEdit::METHOD {
            // `resp` goes away without an answer: that one comes from the user's window, and the
            // thread that reads what the server says must not wait for it.
            return self.apply_edit(id, params, resp);
        }
        if let Err(err) = self.process_request(method, params, resp.clone()) {
            if err.to_string() == REQUEST_NOT_SUPPORTED {
                // Servers ask for what a client may refuse: the error answers them.
                tracing::debug!(
                    "{} made the request {method}, which Aigent does not support",
                    self.volt_id
                );
            } else {
                tracing::warn!(
                    "the request {method} of {} failed: {err:#}",
                    self.volt_id
                );
            }
            resp.send_err(0, err.to_string());
        }
    }

    fn apply_edit(&self, id: Id, params: Params, resp: &ResponseSender) {
        let params = serde_json::to_value(params)
            .and_then(serde_json::from_value::<ApplyWorkspaceEditParams>);
        match params {
            Ok(params) => {
                let server = self.server_rpc.clone();
                self.catalog_rpc.ask_for_edit(server, id, params.edit);
            }
            Err(err) => {
                tracing::warn!(
                    "{} asked for an edit that is not understood: {err:#}",
                    self.volt_id
                );
                resp.send_err(0, err.to_string());
            }
        }
    }

    pub(crate) fn process_request(
        &mut self,
        method: &str,
        params: Params,
        resp: ResponseSender,
    ) -> Result<()> {
        match method {
            WorkDoneProgressCreate::METHOD => {
                resp.send_null();
            }
            SemanticTokensRefresh::METHOD | InlayHintRefreshRequest::METHOD => {
                resp.send_null();
                self.core_rpc.ask_servers_again();
            }
            RegisterCapability::METHOD => {
                let params: RegistrationParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                self.register_capabilities(params.registrations);
                resp.send_null();
            }
            ExecuteProcess::METHOD => {
                let params: ExecuteProcessParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                let output = self
                    .catalog_rpc
                    .environment
                    .command(params.program)
                    .args(params.args)
                    .output()?;

                resp.send(ExecuteProcessResult {
                    success: output.status.success(),
                    stdout: Some(output.stdout),
                    stderr: Some(output.stderr),
                });
            }
            // Aigent has no debugger. A plugin that gives a language server too must not end on that.
            RegisterDebuggerType::METHOD => resp.send_null(),
            StartLspServer::METHOD => {
                let params: StartLspServerParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                self.start_server(params, Some(resp));
            }
            SendLspNotification::METHOD => {
                let params: SendLspNotificationParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                let lsp_id = params.id;
                let method = params.method;
                let params = params.params;

                // The lsp ids we give the plugins are just the plugin id of the lsp
                let plugin_id = PluginId(lsp_id);

                if !self.spawned_lsp.contains_key(&plugin_id) {
                    return Err(anyhow!("lsp not found, it may have exited"));
                }

                // Send the notification to the plugin
                self.catalog_rpc.send_notification(
                    Some(plugin_id),
                    method,
                    params,
                    None,
                    None,
                    false,
                );
            }
            SendLspRequest::METHOD => {
                let params: SendLspRequestParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                let lsp_id = params.id;
                let method = params.method;
                let params = params.params;

                // The lsp ids we give the plugins are just the plugin id of the lsp
                let plugin_id = PluginId(lsp_id);

                if !self.spawned_lsp.contains_key(&plugin_id) {
                    return Err(anyhow!("lsp not found, it may have exited"));
                }

                // Send the request to the plugin
                self.catalog_rpc.send_request(
                    Some(plugin_id),
                    None,
                    method,
                    params,
                    None,
                    None,
                    false,
                    move |_, res| {
                        // We just directly send it back to the plugin that requested this
                        match res {
                            Ok(res) => {
                                resp.send(SendLspRequestResult { result: res });
                            }
                            Err(err) => {
                                resp.send_err(err.code, err.message);
                            }
                        }
                    },
                );
            }
            _ => return Err(anyhow!(REQUEST_NOT_SUPPORTED)),
        }

        Ok(())
    }

    /// Does what the plugin or the server says by the notification.
    ///
    /// # Errors
    ///
    /// Fails when the parameters are not those of the method.
    pub fn handle_notification(
        &mut self,
        method: &str,
        params: Params,
        from: String,
    ) -> Result<()> {
        match method {
            // TODO: remove this after the next release and once we convert all the existing plugins to use the request.
            StartLspServer::METHOD => {
                self.core_rpc.log(
                    rpc::core::LogLevel::Warn,
                    format!(
                        "[{}] Usage of startLspServer as a notification is deprecated.",
                        self.volt_display_name
                    ),
                    Some(format!("plugin_host::psp::{}::{}::StartLspServer", self.volt_id.author, self.volt_id.name)),
                );

                let params: StartLspServerParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                self.start_server(params, None);
            }
            PublishDiagnostics::METHOD => {
                let diagnostics: PublishDiagnosticsParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                let plugin_id = self.server_rpc.plugin_id;
                self.catalog_rpc
                    .given
                    .lock()
                    .publish(plugin_id, diagnostics);
            }
            Progress::METHOD => {
                let progress: ProgressParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                let plugin_id = self.server_rpc.plugin_id;
                self.catalog_rpc.given.lock().progress(plugin_id, progress);
            }
            ShowMessage::METHOD => {
                let message: ShowMessageParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                let title = format!("Plugin: {}", self.volt_display_name);
                self.catalog_rpc.core_rpc.show_message(title, message);
            }
            LogMessage::METHOD => {
                let mut message: LogMessageParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                message.message = without_message(&message.message).into_owned();
                self.catalog_rpc.core_rpc.log_message(
                    message,
                    format!(
                        "plugin_host::psp::{}::{}::LogMessage",
                        self.volt_id.author, self.volt_id.name
                    ),
                );
            }
            Cancel::METHOD => {
                let params: CancelParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                self.catalog_rpc.core_rpc.cancel(params);
            }
            "experimental/serverStatus" => {
                let param: ServerStatusParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                if !param.is_ok()
                    && let Some(msg) = &param.message
                {
                    self.core_rpc.show_message(
                        from,
                        ShowMessageParams {
                            typ: if param.is_warning() {
                                MessageType::WARNING
                            } else {
                                MessageType::ERROR
                            },
                            message: msg.clone(),
                        },
                    );
                }
                self.catalog_rpc.core_rpc.server_status(param);
            }
            _ => {
                self.core_rpc.log(
                    rpc::core::LogLevel::Warn,
                    format!("host notification {method} not handled"),
                    Some(format!(
                        "plugin_host::psp::{}::{}::{method}",
                        self.volt_id.author, self.volt_id.name
                    )),
                );
            }
        }
        Ok(())
    }

    pub fn handle_did_save_text_document(
        &self,
        language_id: String,
        path: PathBuf,
        text_document: TextDocumentIdentifier,
        text: &Rope,
    ) {
        let (should_send, include_text) =
            self.check_save_capability(language_id.as_str(), &path);
        if !should_send {
            return;
        }
        let params = DidSaveTextDocumentParams {
            text_document,
            text: if include_text {
                Some(text.to_string())
            } else {
                None
            },
        };
        self.server_rpc.server_notification(
            DidSaveTextDocument::METHOD,
            params,
            Some(language_id),
            Some(path),
            false,
        );
    }

    pub(crate) fn handle_did_change_text_document(
        &mut self,
        change: &DocumentChange,
    ) {
        let path = change.document.uri.to_file_path().ok();
        let language_id = &change.language_id;
        if !self.document_supported(Some(language_id), path.as_deref()) {
            return;
        }

        let kind = match &self.server_capabilities.text_document_sync {
            Some(TextDocumentSyncCapability::Kind(kind)) => *kind,
            Some(TextDocumentSyncCapability::Options(options)) => {
                options.change.unwrap_or(TextDocumentSyncKind::NONE)
            }
            None => TextDocumentSyncKind::NONE,
        };
        let content_changes = match kind {
            TextDocumentSyncKind::FULL => change.whole(),
            TextDocumentSyncKind::INCREMENTAL => change.parts(),
            _ => return,
        };
        let params = DidChangeTextDocumentParams {
            text_document: change.document.clone(),
            content_changes,
        };
        self.server_rpc.server_notification(
            DidChangeTextDocument::METHOD,
            params,
            Some(language_id.clone()),
            path,
            false,
        );
    }

    pub fn format_semantic_tokens(
        &self,
        tokens: &SemanticTokens,
        text: &Rope,
        f: Box<dyn RpcCallback<Vec<LineStyle>, RpcError>>,
    ) {
        let result = format_semantic_styles(
            text,
            self.server_capabilities.semantic_tokens_provider.as_ref(),
            tokens,
        )
        .ok_or_else(|| RpcError {
            code: 0,
            message: "can't get styles".to_string(),
        });
        f.call(result);
    }

    /// Starts a server for the plugin, and answers `resp` once it has started or could not.
    fn start_server(
        &mut self,
        params: StartLspServerParams,
        resp: Option<ResponseSender>,
    ) {
        let uri = &params.server_uri;
        let program = match uri.scheme() {
            "file" => uri.to_file_path().ok().map(|p| p.display().to_string()),
            "urn" => Some(uri.path().to_string()),
            _ => None,
        };
        let program = program.unwrap_or_else(|| uri.to_string());
        let plugin_id = PluginId::next();
        self.spawned_lsp
            .insert(plugin_id, SpawnedLspInfo { program, resp });
        let workspace = self.workspace.clone();
        let pwd = self.pwd.clone();
        let catalog_rpc = self.catalog_rpc.clone();
        let volt_id = self.volt_id.clone();
        let volt_display_name = self.volt_display_name.clone();
        let spawner = self.server_rpc.clone();
        let spawner_ended = self.ended.1.clone();
        thread::spawn(move || {
            if let Err(err) = LspClient::start(
                catalog_rpc,
                &params.document_selector,
                workspace,
                volt_id,
                volt_display_name,
                Some(spawner.plugin_id),
                Some(plugin_id),
                pwd,
                &params.server_uri,
                &params.server_args,
                params.options,
                &spawner_ended,
            ) {
                // One that was given up with its plugin has not failed.
                if spawner.stop_was_asked() {
                    tracing::debug!("{err:?}");
                } else {
                    tracing::error!("{err:?}");
                }
                spawner.handle_rpc(PluginServerRpc::Handler(
                    PluginHandlerNotification::SpawnedPluginFailed {
                        plugin_id,
                        why: reason(&err),
                    },
                ));
            }
        });
    }

    pub(crate) fn handle_spawned_plugin_loaded(&mut self, plugin_id: PluginId) {
        let info = self.spawned_lsp.get_mut(&plugin_id);
        if let Some(resp) = info.and_then(|info| info.resp.take()) {
            resp.send(StartLspServerResult { id: plugin_id.0 });
        }
    }

    pub(crate) fn handle_spawned_plugin_failed(
        &mut self,
        plugin_id: PluginId,
        why: &str,
    ) {
        let Some(info) = self.spawned_lsp.remove(&plugin_id) else {
            return;
        };
        let message = format!("{} could not be started: {why}", info.program);
        let title = format!("Plugin: {}", self.volt_display_name);
        self.core_rpc.show_error(&title, message.clone());
        self.core_rpc
            .server_failed(self.volt_display_name.clone(), message.clone());
        if let Some(resp) = info.resp {
            resp.send_err(0, message);
        }
    }
}

/// Information that a plugin associates with a spawned language server.
struct SpawnedLspInfo {
    program: String,
    /// The response sender to use when the lsp is initialized, if the plugin waits for it.
    resp: Option<ResponseSender>,
}

fn format_semantic_styles(
    text: &Rope,
    semantic_tokens_provider: Option<&SemanticTokensServerCapabilities>,
    tokens: &SemanticTokens,
) -> Option<Vec<LineStyle>> {
    let semantic_tokens_provider = semantic_tokens_provider?;
    let semantic_legends = semantic_tokens_legend(semantic_tokens_provider);

    let text = RopeTextRef::new(text);
    let mut highlights = Vec::new();
    let mut line = 0;
    let mut start = 0;
    let mut last_start = 0;
    for semantic_token in &tokens.data {
        if semantic_token.delta_line > 0 {
            line += semantic_token.delta_line as usize;
            start = text.offset_of_line(line);
        }

        let sub_text = text.char_indices_iter(start..);
        start += offset_utf16_to_utf8(sub_text, semantic_token.delta_start as usize);

        let sub_text = text.char_indices_iter(start..);
        let end =
            start + offset_utf16_to_utf8(sub_text, semantic_token.length as usize);

        // A kind that the server has not named cannot be drawn.
        let kind = semantic_legends
            .token_types
            .get(semantic_token.token_type as usize);
        let (Some(kind), true) = (kind, start >= last_start) else {
            continue;
        };
        let kind = kind.as_str().to_string();
        last_start = start;
        highlights.push(LineStyle {
            start,
            end,
            style: Style {
                fg_color: Some(kind),
            },
        });
    }

    Some(highlights)
}

fn semantic_tokens_legend(
    semantic_tokens_provider: &SemanticTokensServerCapabilities,
) -> &SemanticTokensLegend {
    match semantic_tokens_provider {
        SemanticTokensServerCapabilities::SemanticTokensOptions(options) => {
            &options.legend
        }
        SemanticTokensServerCapabilities::SemanticTokensRegistrationOptions(
            options,
        ) => &options.semantic_tokens_options.legend,
    }
}

#[cfg(test)]
mod tests {
    use std::{path::Path, thread, time::Duration};

    use floem_rope::Rope;
    use jsonrpc_lite::{Id, JsonRpc, Params};
    use lsp_types::{SemanticTokens, TextDocumentIdentifier};
    use process::Environment;
    use rpc::{core::CoreRpcHandler, plugin::VoltID, style::LineStyle};
    use serde_json::{Value, json};

    use super::{
        DocumentChange, PathBuf, PluginHandlerNotification, PluginHostHandler,
        PluginServerHandler, PluginServerRpcHandler, ResponseSender, RpcCallback,
        RpcError, handle_plugin_server_message, without_message,
    };
    use crate::PluginCatalogRpcHandler;

    /// Keeps each request's answer to itself, as a plugin host does while a language server
    /// starts, and tells `asked` of it.
    struct NeverAnswers {
        kept: Vec<ResponseSender>,
        asked: crossbeam_channel::Sender<()>,
    }

    impl PluginServerHandler for NeverAnswers {
        fn document_supported(&mut self, _: Option<&str>, _: Option<&Path>) -> bool {
            true
        }

        fn method_registered(&mut self, _: &str) -> bool {
            true
        }

        fn handle_host_notification(&mut self, _: String, _: Params, _: String) {}

        fn handle_host_request(
            &mut self,
            _: Id,
            _: String,
            _: Params,
            answer: ResponseSender,
        ) {
            self.kept.push(answer);
            self.asked.send(()).unwrap();
        }

        fn handle_handler_notification(&mut self, _: PluginHandlerNotification) {}

        fn handle_did_save_text_document(
            &self,
            _: String,
            _: PathBuf,
            _: TextDocumentIdentifier,
            _: Rope,
        ) {
        }

        fn handle_did_change_text_document(&mut self, _: &DocumentChange) {}

        fn format_semantic_tokens(
            &self,
            _: SemanticTokens,
            _: Rope,
            _: Box<dyn RpcCallback<Vec<LineStyle>, RpcError>>,
        ) {
        }
    }

    /// A plugin host that keeps every answer, its main loop's thread, and what tells of a
    /// request that reached it.
    fn host() -> (
        PluginServerRpcHandler,
        thread::JoinHandle<()>,
        crossbeam_channel::Receiver<()>,
    ) {
        let (host, mut handler, was_asked) = host_not_running();
        let main_loop = {
            let host = host.clone();
            thread::spawn(move || host.mainloop(&mut handler))
        };
        (host, main_loop, was_asked)
    }

    fn host_not_running() -> (
        PluginServerRpcHandler,
        NeverAnswers,
        crossbeam_channel::Receiver<()>,
    ) {
        let volt = VoltID {
            author: "author".to_string(),
            name: "name".to_string(),
        };
        let (io_tx, _) = crossbeam_channel::unbounded();
        let host = PluginServerRpcHandler::new(volt, None, None, io_tx);
        let (asked, was_asked) = crossbeam_channel::unbounded();
        let handler = NeverAnswers {
            kept: Vec::new(),
            asked,
        };
        (host, handler, was_asked)
    }

    /// Sends a server's request to `host` on a thread, and returns what brings its answer.
    fn request(
        host: &PluginServerRpcHandler,
    ) -> crossbeam_channel::Receiver<thread::Result<Option<JsonRpc>>> {
        let host = host.clone();
        let (answered, answer) = crossbeam_channel::bounded(1);
        thread::spawn(move || {
            let message = r#"{"jsonrpc":"2.0","id":1,"method":"start"}"#;
            let reply =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    handle_plugin_server_message(&host, message, "test")
                }));
            answered.send(reply).unwrap();
        });
        answer
    }

    const BOUND: Duration = Duration::from_secs(10);

    #[test]
    fn a_request_whose_host_shuts_down_before_the_answer_gets_none() {
        let (host, main_loop, was_asked) = host();
        let answer = request(&host);
        was_asked.recv_timeout(BOUND).expect("the host is asked");
        host.shutdown();
        main_loop.join().unwrap();
        let answer = answer.recv_timeout(BOUND).expect("the request ends");
        assert!(matches!(answer, Ok(None)), "{answer:?}");
    }

    #[test]
    fn a_request_to_a_host_that_has_shut_down_gets_no_answer() {
        let (host, main_loop, _) = host();
        host.shutdown();
        main_loop.join().unwrap();
        let answer = request(&host)
            .recv_timeout(BOUND)
            .expect("the request ends");
        assert!(matches!(answer, Ok(None)), "{answer:?}");
    }

    #[test]
    fn a_request_queued_behind_the_shutdown_gets_no_answer() {
        let (host, mut handler, _was_asked) = host_not_running();
        host.shutdown();
        let queued = host.rpc_rx.len();
        let answer = request(&host);
        let started = std::time::Instant::now();
        while host.rpc_rx.len() == queued {
            assert!(started.elapsed() < BOUND, "the request is not queued");
            thread::sleep(Duration::from_millis(1));
        }
        // The sender looks once whether the host has ended, and finds it has not.
        thread::sleep(Duration::from_millis(100));
        host.mainloop(&mut handler);
        let answer = answer.recv_timeout(BOUND).expect("the request ends");
        assert!(matches!(answer, Ok(None)), "{answer:?}");
    }

    #[test]
    fn a_message_in_the_words_of_a_server_is_left_out() {
        for text in [
            "textDocument/hover failed",
            "missing field `textDocument`",
            "it has read 12 files",
        ] {
            assert_eq!(without_message(text), text);
        }
        for text in [
            r#"got {"jsonrpc":"2.0","method":"exit"}"#,
            r#"wrong: {"textDocument":{"text":"secret"}}"#,
            r#"wrong: "{\"contentChanges\":[{\"text\":\"secret\"}]}""#,
        ] {
            let said = without_message(text);
            let size = text.len();
            assert_eq!(
                said,
                format!("(a text of {size} bytes with a message in it)")
            );
        }
    }

    /// The files are the server's own by the protocol, when it names none.
    #[test]
    fn a_server_that_names_no_files_for_its_saves_is_told_of_its_own() {
        let volt = || VoltID {
            author: "test".to_string(),
            name: "volt".to_string(),
        };
        let core_rpc = CoreRpcHandler::new();
        let (io_tx, _) = crossbeam_channel::unbounded();
        let mut host = PluginHostHandler::new(
            None,
            None,
            volt(),
            "Volt".to_string(),
            &vec![lsp_types::DocumentFilter {
                language: None,
                scheme: None,
                pattern: Some("**/*.txt".to_string()),
            }],
            core_rpc.clone(),
            PluginServerRpcHandler::new(volt(), None, None, io_tx),
            PluginCatalogRpcHandler::new(core_rpc, Environment::inherited()),
        );
        let register = |host: &mut PluginHostHandler, selector: Value| {
            let options =
                json!({ "includeText": true, "documentSelector": selector });
            host.register_capability(lsp_types::Registration {
                id: "saves".to_string(),
                method: "textDocument/didSave".to_string(),
                register_options: Some(options),
            })
            .unwrap();
        };
        let told = |host: &PluginHostHandler| {
            ["/a.txt", "/b.md"]
                .map(|path| host.check_save_capability("", Path::new(path)))
        };
        assert_eq!(told(&host), [(false, false); 2]);
        register(&mut host, Value::Null);
        assert_eq!(told(&host), [(true, true), (false, false)]);
        register(&mut host, json!([{ "pattern": "**/*.md" }]));
        assert_eq!(told(&host), [(false, false), (true, true)]);
    }
}
