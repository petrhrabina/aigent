//! The connection to an agent: the sessions, turns and permission requests on top of
//! JSON-RPC, and the events they make.

use std::{
    collections::{HashMap, HashSet},
    io::{Read, Write},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use crossbeam_channel::{Receiver, Sender, unbounded};
use jsonrpc::{
    Command, ConnectionOptions, ExitStatus, Handler, Peer, Responder, RpcError,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{rpc::Error, types::*};

/// What the log and the errors call the other side.
const AGENT: Peer = Peer {
    log: "acp",
    noun: "agent",
};

/// The response to a request that is on its way.
///
/// Dropping the handle is fine; the response is then discarded.
pub type PendingResponse<R> = jsonrpc::PendingResponse<R, Error>;

/// Something that happened on the connection, delivered in order through the
/// receiver returned by [`Connection::spawn`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// The agent reported progress of a turn (`session/update`).
    SessionUpdate {
        /// The session the update belongs to.
        session: SessionId,
        /// What happened.
        update: SessionUpdate,
        /// `_meta` of the notification, if any.
        meta: Option<Value>,
    },
    /// The agent asks whether it may run a tool. Answer with
    /// [`Client::respond_permission`]; the turn keeps streaming meanwhile.
    PermissionRequest {
        /// Handle to pass to [`Client::respond_permission`].
        request_id: PermissionRequestId,
        /// The session that asks.
        session: SessionId,
        /// The tool call that needs approval.
        tool_call: ToolCallUpdate,
        /// The choices to offer to the user.
        options: Vec<PermissionOption>,
        /// `_meta` of the request, if any.
        meta: Option<Value>,
    },
    /// A turn started with [`Client::prompt`] ended. Exactly one such event
    /// follows every successful `prompt` call, also when the connection dies
    /// (the error then satisfies [`RpcError::is_connection_closed`]).
    PromptFinished {
        /// The session of the turn.
        session: SessionId,
        /// The stop reason, or the error the agent answered with.
        result: Result<PromptResponse, RpcError>,
    },
    /// A notification other than `session/update` (protocol extensions).
    Notification {
        /// The JSON-RPC method.
        method: String,
        /// The parameters, `null` when there were none.
        params: Value,
    },
    /// One line the agent wrote to its standard error.
    Stderr(String),
    /// The connection is over. Sent exactly once. For a process connection
    /// it is the last event: everything the agent wrote before it died is
    /// delivered first.
    Exited {
        /// How the process ended; `None` for stream connections and when the
        /// status could not be determined.
        status: Option<ExitStatus>,
        /// `true` when the client asked for the shutdown (by
        /// [`Client::shutdown`] or by dropping the last [`Client`]).
        expected: bool,
    },
}

/// A permission request the agent is waiting on.
struct PendingPermission {
    responder: Responder,
    session: SessionId,
}

#[derive(Default)]
struct State {
    next_permission_id: u64,
    permissions: HashMap<PermissionRequestId, PendingPermission>,
    /// Number of unfinished turns per session.
    active_prompts: HashMap<SessionId, usize>,
    /// Sessions whose running turn was cancelled: permission requests that
    /// still arrive for them are answered with `cancelled` right away.
    cancelling: HashSet<SessionId>,
}

/// What the client knows of the agent's sessions, and the way of the events to the consumer.
struct Sessions {
    state: Mutex<State>,
    events: Sender<Event>,
    /// The consumer dropped the event receiver (reported once).
    events_gone: AtomicBool,
}

impl Sessions {
    /// The events are unbounded on purpose: the reader thread must never wait for the
    /// consumer.
    fn new() -> (Arc<Self>, Receiver<Event>) {
        let (events, receiver) = unbounded();
        let sessions = Arc::new(Self {
            state: Mutex::new(State::default()),
            events,
            events_gone: AtomicBool::new(false),
        });
        (sessions, receiver)
    }

    fn emit(&self, event: Event) {
        if self.events.send(event).is_err()
            && !self.events_gone.swap(true, Ordering::Relaxed)
        {
            // Not an error: the consumer chose to stop listening. The
            // connection keeps working (requests still resolve) and is torn
            // down when the client is dropped.
            tracing::debug!("acp: event receiver dropped, discarding events");
        }
    }

    /// Reports the end of a turn, with the answer to its `session/prompt`.
    fn prompt_finished(&self, session: SessionId, result: Result<Value, RpcError>) {
        let result = result.and_then(|value| {
            PromptResponse::deserialize(&value).map_err(|err| {
                tracing::warn!("acp: malformed session/prompt response: {err}");
                RpcError::new(
                    RpcError::INVALID_MESSAGE,
                    format!("malformed session/prompt response: {err}"),
                )
            })
        });
        let mut state = self.state.lock();
        state.turn_ended(&session);
        self.emit(Event::PromptFinished { session, result });
    }
}

impl State {
    /// One turn of `session` less.
    fn turn_ended(&mut self, session: &SessionId) {
        match self.active_prompts.get_mut(session) {
            Some(count) if *count > 1 => *count -= 1,
            _ => {
                self.active_prompts.remove(session);
                self.cancelling.remove(session);
            }
        }
    }
}

/// What the agent sends, made into events.
struct Incoming(Arc<Sessions>);

fn respond_permission(responder: Responder, outcome: &PermissionOutcome) {
    // `PermissionOutcome` serialises to a plain map; this cannot fail.
    responder.respond(Ok(json!({ "outcome": outcome })));
}

impl Handler for Incoming {
    fn notification(&self, method: String, params: Value) {
        if method != "session/update" {
            if method.starts_with('_') {
                tracing::debug!("acp: extension notification `{method}`");
            } else {
                tracing::warn!("acp: unknown notification `{method}`");
            }
            self.0.emit(Event::Notification { method, params });
            return;
        }
        let Value::Object(mut params) = params else {
            tracing::warn!("acp: session/update without parameters");
            return;
        };
        let session = match params.remove("sessionId") {
            Some(Value::String(session)) => SessionId(session),
            other => {
                tracing::warn!(
                    "acp: session/update with invalid sessionId {other:?}"
                );
                return;
            }
        };
        let Some(update) = params.remove("update") else {
            tracing::warn!(
                "acp: session/update without `update` (session {session})"
            );
            return;
        };
        self.0.emit(Event::SessionUpdate {
            session,
            update: SessionUpdate::from_value(update),
            meta: params.remove("_meta").filter(|meta| !meta.is_null()),
        });
    }

    fn request(&self, method: &str, params: Value, responder: Responder) {
        if method != "session/request_permission" {
            tracing::warn!(
                "acp: agent called unsupported method `{method}`, replying \
                 \"method not found\""
            );
            responder.method_not_found(method);
            return;
        }
        let request = match RequestPermissionRequest::deserialize(&params) {
            Ok(request) => request,
            Err(err) => {
                tracing::warn!("acp: malformed session/request_permission: {err}");
                responder.respond(Err(RpcError::new(
                    RpcError::INVALID_PARAMS,
                    format!("Invalid params: {err}"),
                )));
                return;
            }
        };
        let mut state = self.0.state.lock();
        if state.cancelling.contains(&request.session_id) {
            tracing::debug!(
                "acp: permission request for cancelled turn of session {}",
                request.session_id
            );
            respond_permission(responder, &PermissionOutcome::Cancelled);
            return;
        }
        state.next_permission_id += 1;
        let request_id = PermissionRequestId(state.next_permission_id);
        state.permissions.insert(
            request_id,
            PendingPermission {
                responder,
                session: request.session_id.clone(),
            },
        );
        // Emitted under the lock so a concurrent `cancel` either sees the
        // request (and answers it) or runs before it is announced.
        self.0.emit(Event::PermissionRequest {
            request_id,
            session: request.session_id,
            tool_call: request.tool_call,
            options: request.options,
            meta: request.meta,
        });
    }

    fn stderr(&self, line: String) {
        self.0.emit(Event::Stderr(line));
    }

    fn exited(&self, status: Option<ExitStatus>, expected: bool) {
        // Nobody can be answered any more.
        self.0.state.lock().permissions.clear();
        self.0.emit(Event::Exited { status, expected });
    }
}

/// Entry points for opening a connection to an agent.
pub struct Connection;

impl Connection {
    /// Starts `command` and connects to it over its stdin and stdout, with
    /// default [`ConnectionOptions`].
    ///
    /// Returns the client handle and the receiver of [`Event`]s. Nothing is
    /// sent yet: call [`Client::initialize`] next.
    pub fn spawn(command: Command) -> Result<(Client, Receiver<Event>), Error> {
        Self::spawn_with(command, ConnectionOptions::default())
    }

    /// Like [`Connection::spawn`] with explicit options.
    pub fn spawn_with(
        command: Command,
        options: ConnectionOptions,
    ) -> Result<(Client, Receiver<Event>), Error> {
        let (sessions, events) = Sessions::new();
        let incoming = Incoming(sessions.clone());
        let rpc = jsonrpc::Client::spawn(&command, AGENT, options, incoming)?;
        Ok((Client { rpc, sessions }, events))
    }

    /// Connects over arbitrary byte streams instead of a child process: the
    /// agent's output is read from `reader`, requests are written to `writer`.
    ///
    /// Meant for tests and for agents reached through something other than a
    /// local process. There is no stderr and no process to kill:
    /// [`Event::Exited`] carries no status and is sent when `reader` ends or
    /// when the client shuts down, whichever comes first. The reader thread
    /// itself only ends when `reader` reports end of file.
    pub fn from_streams<R, W>(
        reader: R,
        writer: W,
        options: ConnectionOptions,
    ) -> Result<(Client, Receiver<Event>), Error>
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
    {
        let (sessions, events) = Sessions::new();
        let incoming = Incoming(sessions.clone());
        let rpc =
            jsonrpc::Client::connect(reader, writer, AGENT, options, incoming)?;
        Ok((Client { rpc, sessions }, events))
    }
}

/// Handle for talking to the agent. Cheap to clone; all methods can be called
/// from any thread and none of them waits for the agent.
///
/// Dropping the last clone shuts the connection down like
/// [`Client::shutdown`].
#[derive(Clone)]
pub struct Client {
    rpc: jsonrpc::Client,
    sessions: Arc<Sessions>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.rpc.fmt(f)
    }
}

impl Client {
    /// Process id of the agent; `None` for a stream connection.
    pub fn pid(&self) -> Option<u32> {
        self.rpc.pid()
    }

    /// Whether the connection no longer accepts requests (the agent exited,
    /// a pipe broke, or shutdown was requested).
    pub fn is_closed(&self) -> bool {
        self.rpc.is_closed()
    }

    /// Sends an arbitrary request and returns a handle for its response.
    ///
    /// This is the generic escape hatch for methods this crate has no typed
    /// wrapper for. The call itself never fails: errors (including a closed
    /// connection) are reported by the returned [`PendingResponse`].
    pub fn request<P, R>(&self, method: &str, params: &P) -> PendingResponse<R>
    where
        P: Serialize + ?Sized,
        R: DeserializeOwned,
    {
        self.rpc.request(method, params)
    }

    /// Sends an arbitrary notification.
    pub fn notify<P>(&self, method: &str, params: &P) -> Result<(), Error>
    where
        P: Serialize + ?Sized,
    {
        Ok(self.rpc.notify(method, params)?)
    }

    /// `initialize`: negotiates the protocol version and exchanges
    /// capabilities. Must be the first request on a connection.
    pub fn initialize(
        &self,
        request: InitializeRequest,
    ) -> PendingResponse<InitializeResponse> {
        self.request("initialize", &request)
    }

    /// `authenticate` with one of the methods the agent advertised. Only
    /// needed when a request fails with [`RpcError::AUTH_REQUIRED`].
    pub fn authenticate(
        &self,
        method_id: impl Into<String>,
    ) -> PendingResponse<Value> {
        self.request(
            "authenticate",
            &AuthenticateRequest {
                method_id: method_id.into(),
                meta: None,
            },
        )
    }

    /// `session/new`: starts a conversation whose working directory is `cwd`
    /// (must be absolute), without MCP servers.
    pub fn new_session(
        &self,
        cwd: impl Into<PathBuf>,
    ) -> PendingResponse<NewSessionResponse> {
        self.new_session_with(NewSessionRequest::new(cwd))
    }

    /// `session/new` with full control over the request.
    pub(crate) fn new_session_with(
        &self,
        request: NewSessionRequest,
    ) -> PendingResponse<NewSessionResponse> {
        self.request("session/new", &request)
    }

    /// `session/set_mode`: switches the session to another mode.
    pub fn set_mode(
        &self,
        session: &SessionId,
        mode: impl Into<SessionModeId>,
    ) -> PendingResponse<Value> {
        self.request(
            "session/set_mode",
            &SetSessionModeRequest {
                session_id: session.clone(),
                mode_id: mode.into(),
            },
        )
    }

    /// `session/set_config_option`: sets a configuration option (model,
    /// effort, ...) to the value with the given id, or to a boolean. The
    /// response contains the complete new option list as raw JSON.
    pub fn set_config_option(
        &self,
        session: &SessionId,
        config_id: impl Into<String>,
        value: impl Into<Value>,
    ) -> PendingResponse<Value> {
        let value = value.into();
        let value_type = value.is_boolean().then(|| "boolean".to_string());
        self.request(
            "session/set_config_option",
            &SetSessionConfigOptionRequest {
                session_id: session.clone(),
                config_id: config_id.into(),
                value,
                value_type,
            },
        )
    }

    /// `session/prompt`: sends a user message and starts a turn.
    ///
    /// Returns immediately. Progress arrives as [`Event::SessionUpdate`] and
    /// [`Event::PermissionRequest`]; the end of the turn as exactly one
    /// [`Event::PromptFinished`]. Fails with [`Error::Closed`] (and then
    /// produces no event) when the connection is already closed.
    pub fn prompt(
        &self,
        session: &SessionId,
        content: Vec<ContentBlock>,
    ) -> Result<(), Error> {
        let request = PromptRequest {
            session_id: session.clone(),
            prompt: content,
            meta: None,
        };
        let params =
            serde_json::to_value(&request).map_err(|source| Error::Serialize {
                method: "session/prompt".to_string(),
                source,
            })?;
        // Counted first: the answer may come before `request_with` returns.
        *self
            .sessions
            .state
            .lock()
            .active_prompts
            .entry(session.clone())
            .or_insert(0) += 1;
        let sessions = self.sessions.clone();
        let of = session.clone();
        let sent = self
            .rpc
            .request_with("session/prompt", params, move |result| {
                sessions.prompt_finished(of, result)
            });
        if sent.is_err() {
            self.sessions.state.lock().turn_ended(session);
        }
        Ok(sent?)
    }

    /// `session/cancel`: asks the agent to stop the running turn of `session`.
    ///
    /// As the protocol requires, every permission request of that session
    /// that is still pending is answered with `cancelled`; their handles are
    /// returned so the UI can dismiss the dialogs. Permission requests that
    /// arrive later for the same turn are answered with `cancelled` without
    /// producing an event. The turn then ends with a
    /// [`Event::PromptFinished`], normally with [`StopReason::Cancelled`].
    pub fn cancel(
        &self,
        session: &SessionId,
    ) -> Result<Vec<PermissionRequestId>, Error> {
        let mut state = self.sessions.state.lock();
        self.rpc.notify(
            "session/cancel",
            &CancelNotification {
                session_id: session.clone(),
            },
        )?;
        if state.active_prompts.contains_key(session) {
            state.cancelling.insert(session.clone());
        }
        let mut cancelled: Vec<PermissionRequestId> = state
            .permissions
            .iter()
            .filter(|(_, permission)| &permission.session == session)
            .map(|(id, _)| *id)
            .collect();
        cancelled.sort();
        for id in &cancelled {
            if let Some(permission) = state.permissions.remove(id) {
                respond_permission(
                    permission.responder,
                    &PermissionOutcome::Cancelled,
                );
            }
        }
        Ok(cancelled)
    }

    /// Answers a permission request announced by [`Event::PermissionRequest`].
    pub fn respond_permission(
        &self,
        request_id: PermissionRequestId,
        outcome: PermissionOutcome,
    ) -> Result<(), Error> {
        if self.is_closed() {
            return Err(Error::Closed);
        }
        let permission = self
            .sessions
            .state
            .lock()
            .permissions
            .remove(&request_id)
            .ok_or(Error::UnknownPermissionRequest(request_id))?;
        respond_permission(permission.responder, &outcome);
        Ok(())
    }

    /// Ends the connection: closes the agent's stdin so it can exit cleanly,
    /// and kills it (with its process group) if it is still running after
    /// [`ConnectionOptions::shutdown_grace`].
    ///
    /// Does not block and may be called more than once. The end is announced
    /// by [`Event::Exited`] with `expected: true`; use
    /// [`Client::wait_exited`] to wait for it.
    pub fn shutdown(&self) {
        self.rpc.shutdown();
    }

    /// Waits until [`Event::Exited`] has been sent, for at most `timeout`.
    /// Returns whether the connection has ended.
    pub fn wait_exited(&self, timeout: Duration) -> bool {
        self.rpc.wait_exited(timeout)
    }
}
