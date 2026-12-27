//! An [`AgentBackend`] that drives a real `acp::Connection` in this process.
//!
//! One thread owns the connection. It executes [`AgentRequest`]s and reports
//! everything, in one total order, through the `emit` closure it was given.
//! It never waits for the agent, so `Stop` and `Cancel` always get through.
//!
//! The editor's backend process can use this type as it is: give it an `emit`
//! that sends each [`AgentEvent`] over the editor's RPC and call
//! [`AgentBackend::send`] with each [`AgentRequest`] the UI sends. Nothing in
//! this module touches the UI toolkit.

use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
};

use acp::{
    AgentCommand, Client, Connection, ConnectionOptions, Event, Implementation,
    InitializeRequest, InitializeResponse, NewSessionResponse, RpcError,
};
use crossbeam_channel::{Receiver, Sender, never, select, unbounded};
use floem::reactive::{ExtSendTrigger, register_ext_trigger};
use serde::Deserialize;
use serde_json::Value;

use crate::protocol::{
    AgentBackend, AgentEvent, AgentRequest, AgentStart, FailedRequest,
};

/// Tunables of a [`LocalBackend`].
#[derive(Debug, Clone)]
pub struct LocalBackendOptions {
    /// Options of the ACP connection (shutdown grace period, line limit).
    pub connection: ConnectionOptions,
    /// How this client introduces itself in `initialize`.
    pub client_info: Implementation,
}

impl Default for LocalBackendOptions {
    fn default() -> Self {
        Self {
            connection: ConnectionOptions::default(),
            client_info: Implementation::new("agent_ui", env!("CARGO_PKG_VERSION")),
        }
    }
}

/// Runs an agent as a child process of this process and speaks ACP to it.
///
/// Cheap to clone and `Send`. When the last clone is dropped the agent is
/// shut down; events keep being emitted until `acp::Event::Exited`.
#[derive(Debug, Clone)]
pub struct LocalBackend {
    requests: Sender<AgentRequest>,
}

impl LocalBackend {
    /// Starts the backend thread for `command` with default options.
    ///
    /// The agent itself is only started by [`AgentRequest::Start`]. `emit`
    /// is called on the backend thread with every event, in order.
    pub fn spawn(
        command: AgentCommand,
        emit: impl Fn(AgentEvent) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn_with(command, LocalBackendOptions::default(), emit)
    }

    /// Like [`LocalBackend::spawn`] with explicit options.
    pub fn spawn_with(
        command: AgentCommand,
        options: LocalBackendOptions,
        emit: impl Fn(AgentEvent) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (requests, incoming) = unbounded();
        let actor = Actor {
            command,
            options,
            emit: Box::new(emit),
            conn: None,
        };
        thread::Builder::new()
            .name("agent-ui-backend".to_string())
            .spawn(move || actor.run(incoming))?;
        Ok(Self { requests })
    }
}

impl AgentBackend for LocalBackend {
    fn send(&self, request: AgentRequest) {
        if let Err(err) = self.requests.send(request) {
            // Only possible when the backend thread panicked.
            tracing::error!(
                "agent_ui: backend thread is gone, dropping {:?}",
                err.into_inner()
            );
        }
    }
}

type Response = Receiver<Result<Value, RpcError>>;

/// A live connection and the responses it still waits for.
struct Conn {
    client: Client,
    events: Receiver<Event>,
    cwd: PathBuf,
    /// The pending `initialize`.
    init: Option<Response>,
    /// The pending `session/new`.
    session: Option<Response>,
    /// `initialize` succeeded.
    initialized: bool,
    /// The start sequence (up to the first session) is still running.
    starting: bool,
}

struct Actor {
    command: AgentCommand,
    options: LocalBackendOptions,
    emit: Box<dyn Fn(AgentEvent) + Send>,
    conn: Option<Conn>,
}

impl Actor {
    fn run(mut self, incoming: Receiver<AgentRequest>) {
        let mut incoming = Some(incoming);
        loop {
            if incoming.is_none() && self.conn.is_none() {
                break;
            }
            let requests = incoming.clone().unwrap_or_else(never);
            let (events, init, session) = match &self.conn {
                Some(conn) => (
                    conn.events.clone(),
                    conn.init.clone().unwrap_or_else(never),
                    conn.session.clone().unwrap_or_else(never),
                ),
                None => (never(), never(), never()),
            };
            select! {
                recv(requests) -> request => match request {
                    Ok(request) => self.handle_request(request),
                    Err(_) => {
                        // Every handle is dropped: stop the agent and keep
                        // forwarding until it is gone.
                        incoming = None;
                        if let Some(conn) = &self.conn {
                            conn.client.shutdown();
                        }
                    }
                },
                recv(init) -> result => self.on_initialized(flatten(result)),
                recv(session) -> result => self.on_session(flatten(result)),
                recv(events) -> event => match event {
                    Ok(event) => {
                        // A response that was resolved before this event was
                        // produced must be reported before it.
                        self.poll_responses();
                        self.forward(event);
                    }
                    Err(_) => {
                        tracing::debug!("agent_ui: agent event stream ended");
                        self.conn = None;
                    }
                },
            }
        }
        tracing::debug!("agent_ui: backend thread finished");
    }

    fn emit(&self, event: AgentEvent) {
        (self.emit)(event);
    }

    fn poll_responses(&mut self) {
        let Some(conn) = &self.conn else { return };
        if let Some(result) = conn.init.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.on_initialized(result);
        }
        let Some(conn) = &self.conn else { return };
        if let Some(result) = conn.session.as_ref().and_then(|rx| rx.try_recv().ok())
        {
            self.on_session(result);
        }
    }

    fn forward(&mut self, event: Event) {
        let exited = matches!(event, Event::Exited { .. });
        self.emit(AgentEvent::Acp(event));
        if exited {
            self.conn = None;
        }
    }

    fn handle_request(&mut self, request: AgentRequest) {
        match request {
            AgentRequest::Start(start) => self.start(start),
            AgentRequest::NewSession => self.new_session(),
            AgentRequest::Prompt { session, content } => {
                let result = match &self.conn {
                    Some(conn) => conn
                        .client
                        .prompt(&session, content)
                        .map_err(|err| err.to_string()),
                    None => Err(NOT_RUNNING.to_string()),
                };
                if let Err(message) = result {
                    self.fail(FailedRequest::Prompt { session }, message);
                }
            }
            AgentRequest::Cancel { session } => {
                let result = match &self.conn {
                    Some(conn) => conn
                        .client
                        .cancel(&session)
                        .map(|_| ())
                        .map_err(|err| err.to_string()),
                    None => Err(NOT_RUNNING.to_string()),
                };
                if let Err(message) = result {
                    self.fail(FailedRequest::Cancel { session }, message);
                }
            }
            AgentRequest::RespondPermission {
                request_id,
                outcome,
            } => {
                let result = match &self.conn {
                    Some(conn) => conn
                        .client
                        .respond_permission(request_id, outcome)
                        .map_err(|err| err.to_string()),
                    None => Err(NOT_RUNNING.to_string()),
                };
                if let Err(message) = result {
                    self.fail(
                        FailedRequest::RespondPermission { request_id },
                        message,
                    );
                }
            }
            AgentRequest::Stop => match &self.conn {
                Some(conn) => conn.client.shutdown(),
                None => {
                    // Keep the promise that `Stop` is answered by `Exited`.
                    tracing::debug!("agent_ui: stop without a running agent");
                    self.emit(AgentEvent::Acp(Event::Exited {
                        status: None,
                        expected: true,
                    }));
                }
            },
        }
    }

    fn fail(&self, request: FailedRequest, message: String) {
        tracing::warn!("agent_ui: {request:?} failed: {message}");
        self.emit(AgentEvent::RequestFailed { request, message });
    }

    fn start(&mut self, start: AgentStart) {
        if let Some(old) = self.conn.take() {
            tracing::info!("agent_ui: restarting the agent");
            old.client.shutdown();
        }
        let mut command = self.command.clone();
        if command.cwd.is_none() {
            command.cwd = Some(start.cwd.clone());
        }
        match Connection::spawn_with(command, self.options.connection.clone()) {
            Ok((client, events)) => {
                let init = client
                    .initialize(InitializeRequest::new(
                        self.options.client_info.clone(),
                    ))
                    .into_receiver();
                self.conn = Some(Conn {
                    client,
                    events,
                    cwd: start.cwd,
                    init: Some(init),
                    session: None,
                    initialized: false,
                    starting: true,
                });
            }
            Err(err) => {
                tracing::error!("agent_ui: {err}");
                self.emit(AgentEvent::StartFailed {
                    message: err.to_string(),
                });
            }
        }
    }

    fn on_initialized(&mut self, result: Result<Value, RpcError>) {
        let Some(conn) = &mut self.conn else { return };
        conn.init = None;
        let response = result.map_err(|err| err.to_string()).and_then(|value| {
            InitializeResponse::deserialize(&value)
                .map_err(|err| format!("unexpected response to `initialize`: {err}"))
        });
        let response = match response {
            Ok(response) if response.is_supported_version() => response,
            Ok(response) => {
                let message = format!(
                    "the agent speaks ACP protocol version {}, this client \
                     needs version {}",
                    response.protocol_version,
                    acp::PROTOCOL_VERSION
                );
                return self.start_failed(message);
            }
            Err(err) => {
                return self
                    .start_failed(format!("could not initialize the agent: {err}"));
            }
        };
        conn.initialized = true;
        conn.session = Some(conn.client.new_session(&conn.cwd).into_receiver());
        let agent_name = response
            .agent_info
            .map(|info| info.title.unwrap_or(info.name))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| {
                self.command
                    .program
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Agent".to_string())
            });
        self.emit(AgentEvent::Started {
            agent_name,
            protocol: response.protocol_version,
        });
    }

    fn new_session(&mut self) {
        let failure = match &mut self.conn {
            None => NOT_RUNNING,
            Some(conn) if !conn.initialized => "the agent is still starting",
            Some(conn) if conn.session.is_some() => {
                tracing::debug!("agent_ui: a session is already being created");
                return;
            }
            Some(conn) => {
                conn.session =
                    Some(conn.client.new_session(&conn.cwd).into_receiver());
                return;
            }
        };
        self.fail(FailedRequest::NewSession, failure.to_string());
    }

    fn on_session(&mut self, result: Result<Value, RpcError>) {
        let Some(conn) = &mut self.conn else { return };
        conn.session = None;
        let starting = std::mem::take(&mut conn.starting);
        let response = result.map_err(|err| err.to_string()).and_then(|value| {
            NewSessionResponse::deserialize(&value).map_err(|err| {
                format!("unexpected response to `session/new`: {err}")
            })
        });
        match response {
            Ok(response) => self.emit(AgentEvent::SessionCreated {
                session: response.session_id,
                modes: response.modes,
                config_options: response.config_options.unwrap_or_default(),
            }),
            Err(err) if starting => {
                self.start_failed(format!("could not create a session: {err}"))
            }
            Err(err) => self.fail(FailedRequest::NewSession, err),
        }
    }

    /// Reports a failed start and stops the agent. The connection is kept
    /// until its `Exited` event has been forwarded.
    fn start_failed(&mut self, message: String) {
        tracing::error!("agent_ui: {message}");
        if let Some(conn) = &mut self.conn {
            conn.starting = false;
            conn.client.shutdown();
        }
        self.emit(AgentEvent::StartFailed { message });
    }
}

const NOT_RUNNING: &str = "the agent is not running";

/// A response channel that ended without a value means the connection state
/// was torn down.
fn flatten(
    result: Result<Result<Value, RpcError>, crossbeam_channel::RecvError>,
) -> Result<Value, RpcError> {
    result.unwrap_or_else(|_| {
        Err(RpcError::new(
            RpcError::CONNECTION_CLOSED,
            "connection to the agent is closed",
        ))
    })
}

/// Hands [`AgentEvent`]s from any thread to a handler on the UI thread.
///
/// Made by [`ui_event_sender`]. Cheap to clone.
#[derive(Clone)]
pub struct UiEventSender {
    queue: Arc<Mutex<VecDeque<AgentEvent>>>,
    trigger: ExtSendTrigger,
}

impl std::fmt::Debug for UiEventSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UiEventSender").finish_non_exhaustive()
    }
}

impl UiEventSender {
    /// Queues `event` for the UI thread and wakes it.
    pub fn send(&self, event: AgentEvent) {
        lock(&self.queue).push_back(event);
        register_ext_trigger(self.trigger);
    }
}

fn lock(
    queue: &Mutex<VecDeque<AgentEvent>>,
) -> std::sync::MutexGuard<'_, VecDeque<AgentEvent>> {
    // The queue is only pushed to and drained; a panic cannot leave it in a
    // state that is unsafe to read.
    queue
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Makes a sender whose events are given to `handler` on this (the UI)
/// thread, in order, until the current reactive scope is disposed.
///
/// Typical use: `let sender = ui_event_sender(move |event|
/// data.handle_event(event));` and then
/// `LocalBackend::spawn(command, move |event| sender.send(event))`.
/// Everything that is queued when the UI thread wakes up is handled in one
/// delivery, so a burst of streamed chunks causes one round of UI updates.
pub fn ui_event_sender(handler: impl Fn(AgentEvent) + 'static) -> UiEventSender {
    let queue = Arc::new(Mutex::new(VecDeque::new()));
    let trigger = ExtSendTrigger::new();
    let pending = queue.clone();
    trigger.on_delivery(move || {
        loop {
            let batch = std::mem::take(&mut *lock(&pending));
            if batch.is_empty() {
                break;
            }
            for event in batch {
                handler(event);
            }
        }
    });
    UiEventSender { queue, trigger }
}
