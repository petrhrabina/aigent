//! The connection to an agent: threads, request bookkeeping and events.

use std::{
    collections::{HashMap, HashSet},
    io::{BufReader, Read, Write},
    marker::PhantomData,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use crate::{
    process::{AgentCommand, AgentProcess, ExitStatus},
    rpc::{Error, RpcError},
    transport::{self, Line},
    types::*,
};

/// Default for [`ConnectionOptions::shutdown_grace`].
pub(crate) const DEFAULT_SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// Default for [`ConnectionOptions::max_line_bytes`]: 64 MiB.
pub(crate) const DEFAULT_MAX_LINE_BYTES: usize = 64 * 1024 * 1024;

/// Longest stderr line that is forwarded in full; longer ones are truncated.
const MAX_STDERR_LINE_BYTES: usize = 64 * 1024;

/// How long the process watcher waits for the output readers to drain after
/// the agent has exited before it reports the exit anyway.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

/// Tunables of a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionOptions {
    /// How long the agent gets to exit by itself after its stdin was closed
    /// before it is killed.
    pub shutdown_grace: Duration,
    /// Longest accepted message in bytes. A longer line is skipped (and logged
    /// at WARN) without being held in memory, so garbage on the agent's stdout
    /// cannot make the client allocate without bound.
    pub max_line_bytes: usize,
}

impl Default for ConnectionOptions {
    fn default() -> Self {
        Self {
            shutdown_grace: DEFAULT_SHUTDOWN_GRACE,
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
        }
    }
}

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

/// A message for the writer thread.
enum Outgoing {
    /// One serialised JSON-RPC message (without the newline).
    Line(String),
    /// Close the agent's stdin and stop.
    Close,
}

/// Who waits for the response to a request we sent.
enum Pending {
    /// A [`PendingResponse`] handle.
    Waiter(Sender<Result<Value, RpcError>>),
    /// A turn; its end becomes [`Event::PromptFinished`].
    Prompt(SessionId),
}

/// A permission request the agent is waiting on.
struct PendingPermission {
    /// The JSON-RPC id the agent used.
    rpc_id: Value,
    session: SessionId,
}

#[derive(Default)]
struct State {
    /// No further requests are accepted.
    closed: bool,
    next_request_id: u64,
    pending: HashMap<u64, Pending>,
    next_permission_id: u64,
    permissions: HashMap<PermissionRequestId, PendingPermission>,
    /// Number of unfinished turns per session.
    active_prompts: HashMap<SessionId, usize>,
    /// Sessions whose running turn was cancelled: permission requests that
    /// still arrive for them are answered with `cancelled` right away.
    cancelling: HashSet<SessionId>,
    /// [`Event::Exited`] was sent.
    exited: bool,
}

struct Shared {
    state: Mutex<State>,
    exited: Condvar,
    outgoing: Sender<Outgoing>,
    events: Sender<Event>,
    /// The consumer dropped the event receiver (reported once).
    events_gone: AtomicBool,
    shutdown_requested: AtomicBool,
    termination_started: AtomicBool,
    process: Option<Arc<AgentProcess>>,
    options: ConnectionOptions,
}

impl Shared {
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

    fn send_line(&self, message: &Value) {
        if self
            .outgoing
            .send(Outgoing::Line(message.to_string()))
            .is_err()
        {
            // The writer only stops after `Close` or a write error; both
            // already closed the connection and failed the pending requests.
            tracing::debug!("acp: writer is gone, dropping outgoing message");
        }
    }

    fn send_response(&self, rpc_id: &Value, result: Result<Value, RpcError>) {
        let message = match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": rpc_id, "result": result}),
            Err(error) => json!({"jsonrpc": "2.0", "id": rpc_id, "error": error}),
        };
        self.send_line(&message);
    }

    fn send_permission_outcome(&self, rpc_id: &Value, outcome: &PermissionOutcome) {
        // `PermissionOutcome` serialises to a plain map; this cannot fail.
        self.send_response(rpc_id, Ok(json!({ "outcome": outcome })));
    }

    /// Registers `pending` and queues the request. Gives `pending` back when
    /// the connection is closed.
    fn start_request(
        &self,
        method: &str,
        params: Value,
        pending: Pending,
    ) -> Result<(), Pending> {
        let mut state = self.state.lock();
        if state.closed {
            return Err(pending);
        }
        state.next_request_id += 1;
        let id = state.next_request_id;
        if let Pending::Prompt(session) = &pending {
            *state.active_prompts.entry(session.clone()).or_insert(0) += 1;
        }
        state.pending.insert(id, pending);
        // Queued under the lock so ids reach the wire in increasing order.
        self.send_line(
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        );
        Ok(())
    }

    /// Delivers the outcome of a request to whoever waits for it. Must not be
    /// called with the state lock held.
    fn resolve(&self, pending: Pending, result: Result<Value, RpcError>) {
        match pending {
            Pending::Waiter(sender) => {
                if sender.send(result).is_err() {
                    // The caller dropped its `PendingResponse`: it does not
                    // want the result, so there is nobody to tell.
                    tracing::debug!("acp: response arrived for a dropped handle");
                }
            }
            Pending::Prompt(session) => {
                let result = result.and_then(|value| {
                    PromptResponse::deserialize(&value).map_err(|err| {
                        tracing::warn!(
                            "acp: malformed session/prompt response: {err}"
                        );
                        RpcError::new(
                            RpcError::INVALID_MESSAGE,
                            format!("malformed session/prompt response: {err}"),
                        )
                    })
                });
                let mut state = self.state.lock();
                let finished = match state.active_prompts.get_mut(&session) {
                    Some(count) if *count > 1 => {
                        *count -= 1;
                        false
                    }
                    _ => true,
                };
                if finished {
                    state.active_prompts.remove(&session);
                    state.cancelling.remove(&session);
                }
                // Emitted under the lock so that `Exited` cannot overtake it.
                self.emit(Event::PromptFinished { session, result });
            }
        }
    }

    /// Closes the connection for new requests and fails everything that is
    /// still waiting. Idempotent.
    fn fail_pending(&self) {
        let pending: Vec<Pending> = {
            let mut state = self.state.lock();
            state.closed = true;
            state.permissions.clear();
            state.pending.drain().map(|(_, pending)| pending).collect()
        };
        for pending in pending {
            self.resolve(pending, Err(RpcError::connection_closed()));
        }
    }

    /// Reports the end of the connection, once.
    fn emit_exited(&self, status: Option<ExitStatus>) {
        self.fail_pending();
        let mut state = self.state.lock();
        if state.exited {
            return;
        }
        state.exited = true;
        let expected = self.shutdown_requested.load(Ordering::SeqCst);
        match (expected, status) {
            (true, Some(status)) => tracing::info!("acp: agent stopped ({status})"),
            (true, None) => tracing::info!("acp: agent connection closed"),
            // A crash of the agent is told to the user by whoever shows the
            // `Exited` event; it is no fault of this application.
            (false, Some(status)) => {
                tracing::warn!("acp: agent exited unexpectedly ({status})")
            }
            (false, None) => {
                tracing::warn!("acp: agent connection ended unexpectedly")
            }
        }
        self.emit(Event::Exited { status, expected });
        self.exited.notify_all();
    }

    /// Starts tearing the connection down: closes the agent's stdin and makes
    /// sure the process is gone after the grace period. Idempotent, does not
    /// block.
    fn begin_termination(self: &Arc<Self>) {
        if self.termination_started.swap(true, Ordering::SeqCst) {
            return;
        }
        self.state.lock().closed = true;
        if self.outgoing.send(Outgoing::Close).is_err() {
            // The writer already stopped after a write error, which closed
            // the agent's stdin as well.
            tracing::debug!("acp: writer already stopped");
        }
        let Some(process) = self.process.clone() else {
            // Nothing to wait for on a stream connection.
            self.emit_exited(None);
            return;
        };
        let grace = self.options.shutdown_grace;
        let requested = self.shutdown_requested.load(Ordering::SeqCst);
        let killer = process.clone();
        // Keeps the event channel open until this thread has finished (and
        // logged), so "channel disconnected" means every thread is gone.
        let shared = self.clone();
        let spawned = spawn_thread("acp-kill", move || {
            let _shared = shared;
            if !killer.wait_exited(grace) && killer.kill_tree() {
                if requested {
                    tracing::warn!(
                        "acp: agent {} did not exit within {grace:?} after its \
                         stdin was closed, killed it",
                        killer.pid()
                    );
                } else {
                    tracing::warn!(
                        "acp: agent {} closed its output but kept running, \
                         killed it",
                        killer.pid()
                    );
                }
            }
        });
        if let Err(err) = spawned {
            tracing::warn!(
                "acp: could not start the shutdown timer ({err}), killing agent {} now",
                process.pid()
            );
            process.kill_tree();
        }
    }

    fn shutdown(self: &Arc<Self>) {
        self.shutdown_requested.store(true, Ordering::SeqCst);
        self.begin_termination();
    }

    // -- incoming messages ---------------------------------------------------

    fn handle_line(&self, line: &[u8]) {
        let line = transport::trim(line);
        if line.is_empty() {
            return;
        }
        let value: Value = match serde_json::from_slice(line) {
            Ok(value) => value,
            Err(err) => {
                tracing::warn!(
                    "acp: skipping non-JSON line from agent ({err}): {}",
                    transport::preview(line)
                );
                return;
            }
        };
        let Value::Object(mut message) = value else {
            tracing::warn!(
                "acp: skipping JSON line that is not an object: {}",
                transport::preview(line)
            );
            return;
        };
        let id = message.remove("id").filter(|id| !id.is_null());
        let method = match message.remove("method") {
            Some(Value::String(method)) => Some(method),
            Some(other) => {
                tracing::warn!(
                    "acp: skipping message with non-string method {other}"
                );
                return;
            }
            None => None,
        };
        match (method, id) {
            (Some(method), Some(id)) => {
                let params = message.remove("params").unwrap_or(Value::Null);
                self.handle_request(&method, id, params);
            }
            (Some(method), None) => {
                let params = message.remove("params").unwrap_or(Value::Null);
                self.handle_notification(method, params);
            }
            (None, Some(id)) => self.handle_response(id, message),
            (None, None) => tracing::warn!(
                "acp: skipping message without id and method: {}",
                transport::preview(line)
            ),
        }
    }

    fn handle_response(&self, id: Value, mut message: Map<String, Value>) {
        let pending = id
            .as_u64()
            .and_then(|id| self.state.lock().pending.remove(&id));
        let Some(pending) = pending else {
            tracing::warn!("acp: response with unknown id {id}");
            return;
        };
        let result = match message.remove("error") {
            Some(error) => {
                Err(RpcError::deserialize(&error).unwrap_or_else(|err| {
                    // Still an error response; keep what the agent sent as data.
                    tracing::warn!("acp: malformed error object from agent: {err}");
                    RpcError {
                        code: RpcError::INTERNAL_ERROR,
                        message: "malformed error object from agent".to_string(),
                        data: Some(error),
                    }
                }))
            }
            None => Ok(message.remove("result").unwrap_or(Value::Null)),
        };
        self.resolve(pending, result);
    }

    fn handle_notification(&self, method: String, params: Value) {
        if method != "session/update" {
            if method.starts_with('_') {
                tracing::debug!("acp: extension notification `{method}`");
            } else {
                tracing::warn!("acp: unknown notification `{method}`");
            }
            self.emit(Event::Notification { method, params });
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
        self.emit(Event::SessionUpdate {
            session,
            update: SessionUpdate::from_value(update),
            meta: params.remove("_meta").filter(|meta| !meta.is_null()),
        });
    }

    fn handle_request(&self, method: &str, id: Value, params: Value) {
        if method != "session/request_permission" {
            tracing::warn!(
                "acp: agent called unsupported method `{method}`, replying \
                 \"method not found\""
            );
            self.send_response(
                &id,
                Err(RpcError::new(
                    RpcError::METHOD_NOT_FOUND,
                    format!("Method not found: {method}"),
                )),
            );
            return;
        }
        let request = match RequestPermissionRequest::deserialize(&params) {
            Ok(request) => request,
            Err(err) => {
                tracing::warn!("acp: malformed session/request_permission: {err}");
                self.send_response(
                    &id,
                    Err(RpcError::new(
                        RpcError::INVALID_PARAMS,
                        format!("Invalid params: {err}"),
                    )),
                );
                return;
            }
        };
        let mut state = self.state.lock();
        if state.cancelling.contains(&request.session_id) {
            tracing::debug!(
                "acp: permission request for cancelled turn of session {}",
                request.session_id
            );
            self.send_permission_outcome(&id, &PermissionOutcome::Cancelled);
            return;
        }
        state.next_permission_id += 1;
        let request_id = PermissionRequestId(state.next_permission_id);
        state.permissions.insert(
            request_id,
            PendingPermission {
                rpc_id: id,
                session: request.session_id.clone(),
            },
        );
        // Emitted under the lock so a concurrent `cancel` either sees the
        // request (and answers it) or runs before it is announced.
        self.emit(Event::PermissionRequest {
            request_id,
            session: request.session_id,
            tool_call: request.tool_call,
            options: request.options,
            meta: request.meta,
        });
    }
}

fn spawn_thread<F>(name: &str, body: F) -> std::io::Result<thread::JoinHandle<()>>
where
    F: FnOnce() + Send + 'static,
{
    thread::Builder::new().name(name.to_string()).spawn(body)
}

fn writer_loop(
    shared: Arc<Shared>,
    mut writer: Box<dyn Write + Send>,
    outgoing: Receiver<Outgoing>,
) {
    for message in outgoing {
        let line = match message {
            Outgoing::Line(line) => line,
            Outgoing::Close => break,
        };
        let written = writer
            .write_all(line.as_bytes())
            .and_then(|()| writer.write_all(b"\n"))
            .and_then(|()| writer.flush());
        if let Err(err) = written {
            if shared.shutdown_requested.load(Ordering::SeqCst) {
                tracing::debug!("acp: write to agent failed during shutdown: {err}");
            } else {
                tracing::warn!("acp: write to agent failed: {err}");
            }
            // Nothing can be sent any more, so nothing can be answered.
            shared.fail_pending();
            drop(writer);
            shared.begin_termination();
            return;
        }
    }
    // Dropping the writer closes the agent's stdin.
}

fn reader_loop(shared: Arc<Shared>, reader: Box<dyn Read + Send>, done: Sender<()>) {
    let mut reader = BufReader::with_capacity(64 * 1024, reader);
    let max = shared.options.max_line_bytes;
    let mut buf = Vec::new();
    loop {
        match transport::read_line(&mut reader, &mut buf, max) {
            Ok(Line::Complete) => shared.handle_line(&buf),
            Ok(Line::Oversized(len)) => tracing::warn!(
                "acp: skipping line of {len} bytes from agent (limit {max} bytes)"
            ),
            Ok(Line::Eof) => break,
            Err(err) => {
                if shared.shutdown_requested.load(Ordering::SeqCst) {
                    tracing::debug!(
                        "acp: read from agent failed in shutdown: {err}"
                    );
                } else {
                    tracing::warn!("acp: read from agent failed: {err}");
                }
                break;
            }
        }
    }
    shared.fail_pending();
    // Tell the process watcher that all output has been delivered.
    drop(done);
    shared.begin_termination();
}

fn stderr_loop(shared: Arc<Shared>, stderr: Box<dyn Read + Send>, done: Sender<()>) {
    let mut reader = BufReader::new(stderr);
    let mut buf = Vec::new();
    loop {
        match transport::read_line(&mut reader, &mut buf, MAX_STDERR_LINE_BYTES) {
            Ok(Line::Complete) => {
                let line = String::from_utf8_lossy(&buf);
                let line = line.trim_end_matches('\r');
                tracing::warn!("acp: agent stderr: {line}");
                shared.emit(Event::Stderr(line.to_string()));
            }
            Ok(Line::Oversized(len)) => {
                tracing::warn!("acp: agent stderr: <line of {len} bytes skipped>");
                shared.emit(Event::Stderr(format!("<line of {len} bytes skipped>")));
            }
            Ok(Line::Eof) => break,
            Err(err) => {
                tracing::debug!("acp: read from agent stderr failed: {err}");
                break;
            }
        }
    }
    drop(done);
}

fn watch_process(
    shared: Arc<Shared>,
    process: Arc<AgentProcess>,
    done: Receiver<()>,
) {
    let status = match process.wait() {
        Ok(status) => Some(status),
        Err(err) => {
            tracing::warn!("acp: could not wait for agent {}: {err}", process.pid());
            None
        }
    };
    // Let the readers deliver what the agent wrote before it died, so that
    // `Exited` really is the last event. The channel disconnects when both
    // readers are finished.
    let deadline = Instant::now() + DRAIN_TIMEOUT;
    loop {
        match done.recv_deadline(deadline) {
            Ok(()) => {}
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!(
                    "acp: agent {} exited but its output pipes stayed open",
                    process.pid()
                );
                break;
            }
        }
    }
    shared.emit_exited(status);
    // Normally a no-op; stops the writer if the agent died on its own.
    shared.begin_termination();
}

/// Entry points for opening a connection to an agent.
pub struct Connection;

impl Connection {
    /// Starts `command` and connects to it over its stdin and stdout, with
    /// default [`ConnectionOptions`].
    ///
    /// Returns the client handle and the receiver of [`Event`]s. Nothing is
    /// sent yet: call [`Client::initialize`] next.
    pub fn spawn(command: AgentCommand) -> Result<(Client, Receiver<Event>), Error> {
        Self::spawn_with(command, ConnectionOptions::default())
    }

    /// Like [`Connection::spawn`] with explicit options.
    pub fn spawn_with(
        command: AgentCommand,
        options: ConnectionOptions,
    ) -> Result<(Client, Receiver<Event>), Error> {
        let (process, pipes) =
            AgentProcess::spawn(&command).map_err(|source| Error::Spawn {
                program: command.program.display().to_string(),
                source,
            })?;
        let process = Arc::new(process);
        tracing::info!(
            "acp: started agent `{}` (pid {})",
            command.program.display(),
            process.pid()
        );
        let (shared, events, outgoing) = new_shared(Some(process.clone()), options);
        let (done_tx, done_rx) = bounded::<()>(0);

        let started = (|| -> std::io::Result<()> {
            let s = shared.clone();
            let stdin: Box<dyn Write + Send> = Box::new(pipes.stdin);
            spawn_thread("acp-writer", move || writer_loop(s, stdin, outgoing))?;
            let s = shared.clone();
            let stdout: Box<dyn Read + Send> = Box::new(pipes.stdout);
            let done = done_tx.clone();
            spawn_thread("acp-reader", move || reader_loop(s, stdout, done))?;
            let s = shared.clone();
            let stderr: Box<dyn Read + Send> = Box::new(pipes.stderr);
            spawn_thread("acp-stderr", move || stderr_loop(s, stderr, done_tx))?;
            let s = shared.clone();
            let p = process.clone();
            spawn_thread("acp-wait", move || watch_process(s, p, done_rx))?;
            Ok(())
        })();
        if let Err(err) = started {
            // Without all threads the connection cannot work: do not leave
            // the process (or a zombie) behind. Threads that did start end
            // when the pipes close.
            shared.shutdown_requested.store(true, Ordering::SeqCst);
            process.kill_tree();
            if let Err(wait_err) = process.wait() {
                tracing::warn!(
                    "acp: could not reap agent after failed start: {wait_err}"
                );
            }
            return Err(Error::Thread(err));
        }
        Ok((Client::new(shared), events))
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
        let (shared, events, outgoing) = new_shared(None, options);
        // Never signalled for streams; only the process watcher listens.
        let (done_tx, _done_rx) = bounded::<()>(0);
        let started = (|| -> std::io::Result<()> {
            let s = shared.clone();
            let writer: Box<dyn Write + Send> = Box::new(writer);
            spawn_thread("acp-writer", move || writer_loop(s, writer, outgoing))?;
            let s = shared.clone();
            let reader: Box<dyn Read + Send> = Box::new(reader);
            spawn_thread("acp-reader", move || reader_loop(s, reader, done_tx))?;
            Ok(())
        })();
        if let Err(err) = started {
            shared.shutdown();
            return Err(Error::Thread(err));
        }
        Ok((Client::new(shared), events))
    }
}

fn new_shared(
    process: Option<Arc<AgentProcess>>,
    options: ConnectionOptions,
) -> (Arc<Shared>, Receiver<Event>, Receiver<Outgoing>) {
    // Unbounded on purpose: the reader thread must never wait for the
    // consumer, and callers must never wait for the agent to read its stdin.
    let (events_tx, events_rx) = unbounded();
    let (outgoing_tx, outgoing_rx) = unbounded();
    let shared = Arc::new(Shared {
        state: Mutex::new(State::default()),
        exited: Condvar::new(),
        outgoing: outgoing_tx,
        events: events_tx,
        events_gone: AtomicBool::new(false),
        shutdown_requested: AtomicBool::new(false),
        termination_started: AtomicBool::new(false),
        process,
        options,
    });
    (shared, events_rx, outgoing_rx)
}

/// Shuts the connection down when the last [`Client`] clone is dropped.
struct ClientGuard {
    shared: Arc<Shared>,
}

impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.shared.shutdown();
    }
}

/// Handle for talking to the agent. Cheap to clone; all methods can be called
/// from any thread and none of them waits for the agent.
///
/// Dropping the last clone shuts the connection down like
/// [`Client::shutdown`].
#[derive(Clone)]
pub struct Client {
    guard: Arc<ClientGuard>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("pid", &self.pid())
            .field("closed", &self.is_closed())
            .finish()
    }
}

impl Client {
    fn new(shared: Arc<Shared>) -> Self {
        Self {
            guard: Arc::new(ClientGuard { shared }),
        }
    }

    fn shared(&self) -> &Arc<Shared> {
        &self.guard.shared
    }

    /// Process id of the agent; `None` for a stream connection.
    pub fn pid(&self) -> Option<u32> {
        self.shared().process.as_ref().map(|process| process.pid())
    }

    /// Whether the connection no longer accepts requests (the agent exited,
    /// a pipe broke, or shutdown was requested).
    pub fn is_closed(&self) -> bool {
        self.shared().state.lock().closed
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
        let (sender, receiver) = bounded(1);
        let pending = Pending::Waiter(sender);
        match serde_json::to_value(params) {
            Ok(params) => {
                if let Err(pending) =
                    self.shared().start_request(method, params, pending)
                {
                    self.shared()
                        .resolve(pending, Err(RpcError::connection_closed()));
                }
            }
            Err(err) => self.shared().resolve(
                pending,
                Err(RpcError::new(
                    RpcError::INVALID_MESSAGE,
                    format!("could not serialise parameters of `{method}`: {err}"),
                )),
            ),
        }
        PendingResponse {
            receiver,
            method: method.to_string(),
            marker: PhantomData,
        }
    }

    /// Sends an arbitrary notification.
    pub fn notify<P>(&self, method: &str, params: &P) -> Result<(), Error>
    where
        P: Serialize + ?Sized,
    {
        let params =
            serde_json::to_value(params).map_err(|source| Error::Serialize {
                method: method.to_string(),
                source,
            })?;
        let state = self.shared().state.lock();
        if state.closed {
            return Err(Error::Closed);
        }
        self.shared().send_line(
            &json!({"jsonrpc": "2.0", "method": method, "params": params}),
        );
        Ok(())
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
        self.shared()
            .start_request(
                "session/prompt",
                params,
                Pending::Prompt(session.clone()),
            )
            .map_err(|_| Error::Closed)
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
        let shared = self.shared();
        let mut state = shared.state.lock();
        if state.closed {
            return Err(Error::Closed);
        }
        shared.send_line(&json!({
            "jsonrpc": "2.0",
            "method": "session/cancel",
            "params": CancelNotification { session_id: session.clone() },
        }));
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
                shared.send_permission_outcome(
                    &permission.rpc_id,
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
        let shared = self.shared();
        let mut state = shared.state.lock();
        if state.closed {
            return Err(Error::Closed);
        }
        let permission = state
            .permissions
            .remove(&request_id)
            .ok_or(Error::UnknownPermissionRequest(request_id))?;
        shared.send_permission_outcome(&permission.rpc_id, &outcome);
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
        self.shared().shutdown();
    }

    /// Waits until [`Event::Exited`] has been sent, for at most `timeout`.
    /// Returns whether the connection has ended.
    pub fn wait_exited(&self, timeout: Duration) -> bool {
        let shared = self.shared();
        let deadline = Instant::now() + timeout;
        let mut state = shared.state.lock();
        while !state.exited {
            if shared.exited.wait_until(&mut state, deadline).timed_out() {
                return state.exited;
            }
        }
        true
    }
}

/// The response to a request that is on its way.
///
/// Dropping the handle is fine; the response is then discarded.
#[must_use = "the request has been sent; wait for the response or drop it explicitly"]
pub struct PendingResponse<R> {
    receiver: Receiver<Result<Value, RpcError>>,
    method: String,
    marker: PhantomData<fn() -> R>,
}

impl<R> std::fmt::Debug for PendingResponse<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingResponse")
            .field("method", &self.method)
            .finish()
    }
}

impl<R: DeserializeOwned> PendingResponse<R> {
    /// Blocks until the agent answers or the connection ends. Never hangs on
    /// a dead agent: a closed connection yields [`Error::Closed`].
    pub fn wait(self) -> Result<R, Error> {
        let result = match self.receiver.recv() {
            Ok(result) => result,
            // The sender lives in the pending map until it is resolved, so
            // this only happens if the connection state was torn down.
            Err(_) => Err(RpcError::connection_closed()),
        };
        self.decode(result)
    }

    /// Like [`PendingResponse::wait`], giving up with [`Error::Timeout`]
    /// after `timeout`. A response that arrives later is discarded.
    pub fn wait_timeout(self, timeout: Duration) -> Result<R, Error> {
        let result = match self.receiver.recv_timeout(timeout) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => {
                return Err(Error::Timeout {
                    method: self.method,
                });
            }
            Err(RecvTimeoutError::Disconnected) => {
                Err(RpcError::connection_closed())
            }
        };
        self.decode(result)
    }

    fn decode(self, result: Result<Value, RpcError>) -> Result<R, Error> {
        let value = result?;
        // Agents answer methods without a result with `null` or `{}`.
        R::deserialize(&value).map_err(|source| Error::InvalidResponse {
            method: self.method,
            source,
        })
    }
}

impl<R> PendingResponse<R> {
    /// The name of the method that was called.
    pub fn method(&self) -> &str {
        &self.method
    }

    /// Converts the handle into the underlying channel, for use in a
    /// `crossbeam_channel::select!`. It yields exactly one message: the raw
    /// JSON result or the error.
    pub fn into_receiver(self) -> Receiver<Result<Value, RpcError>> {
        self.receiver
    }
}
