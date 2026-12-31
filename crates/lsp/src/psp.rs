//! The protocol of plugins and servers: the messages of both ways, and what of it a host does for either.

use std::{
    borrow::Cow,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::Instant,
};

use crate::{
    answers::{Abilities, Coloured},
    ids::{PluginId, RequestId, VoltID},
    refusal::RpcError,
};
use crossbeam_channel::{Receiver, Sender};
use dyn_clone::DynClone;
use floem_rope::Rope;
use jsonrpc_lite::{Id, JsonRpc, Params};
use lsp_types::{
    InitializeResult, SemanticTokens, TextDocumentIdentifier,
    notification::{Cancel, Notification, Progress},
    request::{Request, Shutdown},
};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;

use crate::{
    document_change::DocumentChange,
    filter::{DocumentFilter, is_for},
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

/// Logs the error a plugin or server request ended with, at the level its cause has.
///
/// Nobody being there to answer is how Lapce runs without plugins, and a server that does
/// not answer a method is that server's choice: neither is a failure, so they are DEBUG.
/// A request that ended because its server stopped is a consequence of that stop, which is
/// reported where it happens: WARN. Everything else is an error.
pub fn log_request_error(err: &RpcError) {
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

    SpawnedPluginLoaded {
        plugin_id: PluginId,
    },
    SpawnedPluginFailed {
        plugin_id: PluginId,
        why: String,
    },
    /// The program of the plugin has ended by itself, and why.
    Stopped {
        why: String,
    },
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
        /// See [`ServersRpc::for_request`](crate::ServersRpc).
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
        f: Box<dyn RpcCallback<Vec<Coloured>, RpcError>>,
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
        f: Box<dyn RpcCallback<Vec<Coloured>, RpcError>>,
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
    pub fn end_io(&self) {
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

    pub fn set_initialized(&self) {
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

    pub fn handle_rpc(&self, rpc: PluginServerRpc) {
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
    ///
    /// # Panics
    ///
    /// Panics when the parameters cannot be JSON, which is a fault of ours.
    pub fn server_notification<P: Serialize>(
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

    pub fn server_request_async<P: Serialize>(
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

/// Does what a plugin or a server has sent, and gives the answer when it was a request.
///
/// # Panics
///
/// Never, a message of a kind has what the kind says.
pub fn handle_plugin_server_message(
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
#[must_use]
pub fn without_message(text: &str) -> Cow<'_, str> {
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

/// Why `err` came about, in one line for a message.
#[must_use]
pub fn reason(err: &anyhow::Error) -> String {
    one_line(&err.root_cause().to_string())
}

/// The text without the ends of its lines, cut when it is long.
#[must_use]
pub fn one_line(text: &str) -> String {
    const LONGEST: usize = 200;
    let words: Vec<_> = text.split_whitespace().collect();
    let line = words.join(" ");
    let line = line.trim_end_matches('.');
    match line.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}...", &line[..end]),
        None => line.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::{path::Path, thread, time::Duration};

    use crate::{answers::Coloured, ids::VoltID};
    use floem_rope::Rope;
    use jsonrpc_lite::{Id, JsonRpc, Params};
    use lsp_types::{SemanticTokens, TextDocumentIdentifier};

    use super::{
        DocumentChange, PathBuf, PluginHandlerNotification, PluginServerHandler,
        PluginServerRpcHandler, ResponseSender, RpcCallback, RpcError,
        handle_plugin_server_message, without_message,
    };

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
            _: Box<dyn RpcCallback<Vec<Coloured>, RpcError>>,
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
}
