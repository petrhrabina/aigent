//! The connection to a peer: threads, request bookkeeping and dispatch.

use std::{
    collections::HashMap,
    fmt,
    io::{BufReader, Read, Write},
    marker::PhantomData,
    sync::{
        Arc, Weak,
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
    error::{Error, RpcError},
    process::{Command, ExitStatus, PeerProcess},
    transport::{self, Line},
};

/// What the log and the errors call the other side of a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Peer {
    /// The first word of each line in the log, and of the names of the threads.
    pub log: &'static str,
    /// What the peer is: "agent".
    pub noun: &'static str,
}

impl fmt::Display for Peer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.log)
    }
}

/// Takes what the peer sends. The functions are called in the order things happened, one at a
/// time, mostly on the thread that reads: they must not wait, and least of all for an answer of
/// the peer.
pub trait Handler: Send + Sync + 'static {
    /// The peer asks for something. The answer may come at any time from any thread, the
    /// connection goes on meanwhile.
    fn request(&self, method: &str, params: Value, responder: Responder);

    /// The peer tells something. `params` is `null` when there were none.
    fn notification(&self, method: String, params: Value);

    /// The peer wrote a line to its standard error. It is logged already.
    fn stderr(&self, _line: String) {}

    /// The connection is over, called exactly once. For a process it is the last call:
    /// everything it wrote before it died has been handed over. `status` is `None` for a
    /// stream and when it could not be determined; `expected` says that
    /// [`Client::shutdown`] or the drop of the last [`Client`] asked for the end.
    fn exited(&self, status: Option<ExitStatus>, expected: bool);
}

/// Default for [`ConnectionOptions::shutdown_grace`].
pub(crate) const DEFAULT_SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// Default for [`ConnectionOptions::max_line_bytes`]: 64 MiB.
pub(crate) const DEFAULT_MAX_LINE_BYTES: usize = 64 * 1024 * 1024;

/// Longest stderr line that is forwarded in full; longer ones are truncated.
const MAX_STDERR_LINE_BYTES: usize = 64 * 1024;

/// How long the process watcher waits for the output readers to drain after
/// the peer has exited before it reports the exit anyway.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

/// Tunables of a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionOptions {
    /// How long the peer gets to exit by itself after its stdin was closed
    /// before it is killed.
    pub shutdown_grace: Duration,
    /// Longest accepted message in bytes. A longer line is skipped (and logged
    /// at WARN) without being held in memory, so garbage on the peer's stdout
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

/// A message for the writer thread.
enum Outgoing {
    /// One serialised JSON-RPC message (without the newline).
    Line(String),
    /// Close the peer's stdin and stop.
    Close,
}

/// Takes the answer to a request we sent.
type Done = Box<dyn FnOnce(Result<Value, RpcError>) + Send>;

#[derive(Default)]
struct State {
    /// No further requests are accepted.
    closed: bool,
    next_request_id: u64,
    pending: HashMap<u64, Done>,
    /// The end of the connection is being reported or was reported.
    exiting: bool,
    /// [`Handler::exited`] has returned.
    exited: bool,
}

struct Shared {
    peer: Peer,
    state: Mutex<State>,
    exited: Condvar,
    outgoing: Sender<Outgoing>,
    handler: Box<dyn Handler>,
    shutdown_requested: AtomicBool,
    termination_started: AtomicBool,
    process: Option<Arc<PeerProcess>>,
    options: ConnectionOptions,
}

impl Shared {
    fn send_line(&self, message: &Value) {
        if self
            .outgoing
            .send(Outgoing::Line(message.to_string()))
            .is_err()
        {
            // The writer only stops after `Close` or a write error; both
            // already closed the connection and failed the pending requests.
            tracing::debug!(
                "{}: writer is gone, dropping outgoing message",
                self.peer
            );
        }
    }

    /// Sends the answer to a request of the peer, unless the connection is closed.
    fn send_response(&self, id: &Value, result: Result<Value, RpcError>) {
        let message = match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
        };
        let state = self.state.lock();
        if state.closed {
            tracing::debug!(
                "{}: connection is closed, dropping a response",
                self.peer
            );
            return;
        }
        self.send_line(&message);
    }

    /// Queues a request whose answer goes to `done`. `done` is dropped when the connection is
    /// closed.
    fn start_request(
        &self,
        method: &str,
        params: Value,
        done: Done,
    ) -> Result<(), Error> {
        let mut state = self.state.lock();
        if state.closed {
            return Err(Error::Closed);
        }
        state.next_request_id += 1;
        let id = state.next_request_id;
        state.pending.insert(id, done);
        // Queued under the lock so ids reach the wire in increasing order.
        self.send_line(
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        );
        Ok(())
    }

    /// Closes the connection for new requests and fails everything that is
    /// still waiting. Idempotent.
    fn fail_pending(&self) {
        let pending: Vec<Done> = {
            let mut state = self.state.lock();
            state.closed = true;
            state.pending.drain().map(|(_, done)| done).collect()
        };
        for done in pending {
            done(Err(RpcError::connection_closed(self.peer)));
        }
    }

    /// Reports the end of the connection, once.
    fn report_exit(&self, status: Option<ExitStatus>) {
        self.fail_pending();
        if std::mem::replace(&mut self.state.lock().exiting, true) {
            return;
        }
        let expected = self.shutdown_requested.load(Ordering::SeqCst);
        let Peer { log, noun } = self.peer;
        match (expected, status) {
            (true, Some(status)) => {
                tracing::info!("{log}: {noun} stopped ({status})")
            }
            (true, None) => tracing::info!("{log}: {noun} connection closed"),
            // A crash of the peer is told to the user by whoever handles the
            // exit; it is no fault of this application.
            (false, Some(status)) => {
                tracing::warn!("{log}: {noun} exited unexpectedly ({status})")
            }
            (false, None) => {
                tracing::warn!("{log}: {noun} connection ended unexpectedly")
            }
        }
        self.handler.exited(status, expected);
        self.state.lock().exited = true;
        self.exited.notify_all();
    }

    /// Starts tearing the connection down: closes the peer's stdin and makes
    /// sure the process is gone after the grace period. Idempotent, does not
    /// block.
    fn begin_termination(self: &Arc<Self>) {
        if self.termination_started.swap(true, Ordering::SeqCst) {
            return;
        }
        self.state.lock().closed = true;
        if self.outgoing.send(Outgoing::Close).is_err() {
            // The writer already stopped after a write error, which closed
            // the peer's stdin as well.
            tracing::debug!("{}: writer already stopped", self.peer);
        }
        let Some(process) = self.process.clone() else {
            // Nothing to wait for on a stream connection.
            self.report_exit(None);
            return;
        };
        let grace = self.options.shutdown_grace;
        let requested = self.shutdown_requested.load(Ordering::SeqCst);
        let killer = process.clone();
        // Keeps the handler until this thread has finished (and logged), so
        // that the drop of the handler means every thread is gone.
        let shared = self.clone();
        let Peer { log, noun } = self.peer;
        let spawned = spawn_thread(self.peer, "kill", move || {
            let _shared = shared;
            if !killer.wait_exited(grace) && killer.kill_tree() {
                if requested {
                    tracing::warn!(
                        "{log}: {noun} {} did not exit within {grace:?} after its \
                         stdin was closed, killed it",
                        killer.pid()
                    );
                } else {
                    tracing::warn!(
                        "{log}: {noun} {} closed its output but kept running, \
                         killed it",
                        killer.pid()
                    );
                }
            }
        });
        if let Err(err) = spawned {
            tracing::warn!(
                "{log}: could not start the shutdown timer ({err}), killing {noun} {} now",
                process.pid()
            );
            process.kill_tree();
        }
    }

    fn shutdown(self: &Arc<Self>) {
        self.shutdown_requested.store(true, Ordering::SeqCst);
        self.begin_termination();
    }

    fn handle_line(self: &Arc<Self>, line: &[u8]) {
        let Peer { log, noun } = self.peer;
        let line = transport::trim(line);
        if line.is_empty() {
            return;
        }
        let value: Value = match serde_json::from_slice(line) {
            Ok(value) => value,
            Err(err) => {
                tracing::warn!(
                    "{log}: skipping non-JSON line from {noun} ({err}): {}",
                    transport::preview(line)
                );
                return;
            }
        };
        let Value::Object(mut message) = value else {
            tracing::warn!(
                "{log}: skipping JSON line that is not an object: {}",
                transport::preview(line)
            );
            return;
        };
        let id = message.remove("id").filter(|id| !id.is_null());
        let method = match message.remove("method") {
            Some(Value::String(method)) => Some(method),
            Some(other) => {
                tracing::warn!(
                    "{log}: skipping message with non-string method {other}"
                );
                return;
            }
            None => None,
        };
        match (method, id) {
            (Some(method), Some(id)) => {
                let params = message.remove("params").unwrap_or(Value::Null);
                let responder = Responder {
                    id: Some(id),
                    shared: Arc::downgrade(self),
                };
                self.handler.request(&method, params, responder);
            }
            (Some(method), None) => {
                let params = message.remove("params").unwrap_or(Value::Null);
                self.handler.notification(method, params);
            }
            (None, Some(id)) => self.handle_response(id, message),
            (None, None) => tracing::warn!(
                "{log}: skipping message without id and method: {}",
                transport::preview(line)
            ),
        }
    }

    fn handle_response(&self, id: Value, mut message: Map<String, Value>) {
        let Peer { log, noun } = self.peer;
        let done = id
            .as_u64()
            .and_then(|id| self.state.lock().pending.remove(&id));
        let Some(done) = done else {
            tracing::warn!("{log}: response with unknown id {id}");
            return;
        };
        let result = match message.remove("error") {
            Some(error) => {
                Err(RpcError::deserialize(&error).unwrap_or_else(|err| {
                    // Still an error response; keep what the peer sent as data.
                    tracing::warn!(
                        "{log}: malformed error object from {noun}: {err}"
                    );
                    RpcError {
                        code: RpcError::INTERNAL_ERROR,
                        message: format!("malformed error object from {noun}"),
                        data: Some(error),
                    }
                }))
            }
            None => Ok(message.remove("result").unwrap_or(Value::Null)),
        };
        done(result);
    }
}

fn spawn_thread<F>(
    peer: Peer,
    name: &str,
    body: F,
) -> std::io::Result<thread::JoinHandle<()>>
where
    F: FnOnce() + Send + 'static,
{
    thread::Builder::new()
        .name(format!("{}-{name}", peer.log))
        .spawn(body)
}

fn writer_loop(
    shared: Arc<Shared>,
    mut writer: Box<dyn Write + Send>,
    outgoing: Receiver<Outgoing>,
) {
    let Peer { log, noun } = shared.peer;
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
                tracing::debug!(
                    "{log}: write to {noun} failed during shutdown: {err}"
                );
            } else {
                tracing::warn!("{log}: write to {noun} failed: {err}");
            }
            // Nothing can be sent any more, so nothing can be answered.
            shared.fail_pending();
            drop(writer);
            shared.begin_termination();
            return;
        }
    }
    // Dropping the writer closes the peer's stdin.
}

fn reader_loop(shared: Arc<Shared>, reader: Box<dyn Read + Send>, done: Sender<()>) {
    let Peer { log, noun } = shared.peer;
    let mut reader = BufReader::with_capacity(64 * 1024, reader);
    let max = shared.options.max_line_bytes;
    let mut buf = Vec::new();
    loop {
        match transport::read_line(&mut reader, &mut buf, max) {
            Ok(Line::Complete) => shared.handle_line(&buf),
            Ok(Line::Oversized(len)) => tracing::warn!(
                "{log}: skipping line of {len} bytes from {noun} (limit {max} bytes)"
            ),
            Ok(Line::Eof) => break,
            Err(err) => {
                if shared.shutdown_requested.load(Ordering::SeqCst) {
                    tracing::debug!(
                        "{log}: read from {noun} failed in shutdown: {err}"
                    );
                } else {
                    tracing::warn!("{log}: read from {noun} failed: {err}");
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
    let Peer { log, noun } = shared.peer;
    let mut reader = BufReader::new(stderr);
    let mut buf = Vec::new();
    loop {
        match transport::read_line(&mut reader, &mut buf, MAX_STDERR_LINE_BYTES) {
            Ok(Line::Complete) => {
                let line = String::from_utf8_lossy(&buf);
                let line = line.trim_end_matches('\r');
                tracing::warn!("{log}: {noun} stderr: {line}");
                shared.handler.stderr(line.to_string());
            }
            Ok(Line::Oversized(len)) => {
                tracing::warn!(
                    "{log}: {noun} stderr: <line of {len} bytes skipped>"
                );
                shared
                    .handler
                    .stderr(format!("<line of {len} bytes skipped>"));
            }
            Ok(Line::Eof) => break,
            Err(err) => {
                tracing::debug!("{log}: read from {noun} stderr failed: {err}");
                break;
            }
        }
    }
    drop(done);
}

fn watch_process(
    shared: Arc<Shared>,
    process: Arc<PeerProcess>,
    done: Receiver<()>,
) {
    let Peer { log, noun } = shared.peer;
    let status = match process.wait() {
        Ok(status) => Some(status),
        Err(err) => {
            tracing::warn!(
                "{log}: could not wait for {noun} {}: {err}",
                process.pid()
            );
            None
        }
    };
    // Let the readers deliver what the peer wrote before it died, so that
    // the exit really is the last call. The channel disconnects when both
    // readers are finished.
    let deadline = Instant::now() + DRAIN_TIMEOUT;
    loop {
        match done.recv_deadline(deadline) {
            Ok(()) => {}
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!(
                    "{log}: {noun} {} exited but its output pipes stayed open",
                    process.pid()
                );
                break;
            }
        }
    }
    shared.report_exit(status);
    // Normally a no-op; stops the writer if the peer died on its own.
    shared.begin_termination();
}

/// The answer the peer waits for. One that is dropped unanswered is answered with an error, so
/// that the peer never waits in vain. Nothing is sent once the connection is closed.
pub struct Responder {
    /// The id the peer gave its request, until it is answered.
    id: Option<Value>,
    shared: Weak<Shared>,
}

impl Responder {
    /// The id the peer gave its request, by which it can take it back.
    pub fn id(&self) -> &Value {
        self.id.as_ref().unwrap_or(&Value::Null)
    }

    /// Answers the request.
    pub fn respond(mut self, result: Result<Value, RpcError>) {
        self.send(result);
    }

    /// Answers that the method is not known.
    pub fn method_not_found(self, method: &str) {
        self.respond(Err(RpcError::new(
            RpcError::METHOD_NOT_FOUND,
            format!("Method not found: {method}"),
        )));
    }

    fn send(&mut self, result: Result<Value, RpcError>) {
        if let Some(id) = self.id.take()
            && let Some(shared) = self.shared.upgrade()
        {
            shared.send_response(&id, result);
        }
    }
}

impl fmt::Debug for Responder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Responder").field("id", &self.id).finish()
    }
}

impl Drop for Responder {
    fn drop(&mut self) {
        self.send(Err(RpcError::new(
            RpcError::INTERNAL_ERROR,
            "the request was not answered",
        )));
    }
}

fn new_shared(
    peer: Peer,
    process: Option<Arc<PeerProcess>>,
    options: ConnectionOptions,
    handler: Box<dyn Handler>,
) -> (Arc<Shared>, Receiver<Outgoing>) {
    // Unbounded on purpose: callers must never wait for the peer to read its stdin.
    let (outgoing_tx, outgoing_rx) = unbounded();
    let shared = Arc::new(Shared {
        peer,
        state: Mutex::new(State::default()),
        exited: Condvar::new(),
        outgoing: outgoing_tx,
        handler,
        shutdown_requested: AtomicBool::new(false),
        termination_started: AtomicBool::new(false),
        process,
        options,
    });
    (shared, outgoing_rx)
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

/// Handle for talking to the peer. Cheap to clone; all methods can be called
/// from any thread and none of them waits for the peer.
///
/// Dropping the last clone shuts the connection down like
/// [`Client::shutdown`].
#[derive(Clone)]
pub struct Client {
    guard: Arc<ClientGuard>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("pid", &self.pid())
            .field("closed", &self.is_closed())
            .finish()
    }
}

impl Client {
    /// Starts `command` and connects to it over its stdin and stdout. What it sends goes to
    /// `handler`.
    pub fn spawn(
        command: &Command,
        peer: Peer,
        options: ConnectionOptions,
        handler: impl Handler,
    ) -> Result<Self, Error> {
        let (process, pipes) =
            PeerProcess::spawn(command, peer).map_err(|source| Error::Spawn {
                program: command.program.display().to_string(),
                source,
            })?;
        let process = Arc::new(process);
        let Peer { log, noun } = peer;
        tracing::info!(
            "{log}: started {noun} `{}` (pid {})",
            command.program.display(),
            process.pid()
        );
        let (shared, outgoing) =
            new_shared(peer, Some(process.clone()), options, Box::new(handler));
        let (done_tx, done_rx) = bounded::<()>(0);

        let started = (|| -> std::io::Result<()> {
            let s = shared.clone();
            spawn_thread(peer, "writer", move || {
                writer_loop(s, Box::new(pipes.stdin), outgoing)
            })?;
            let s = shared.clone();
            let done = done_tx.clone();
            spawn_thread(peer, "reader", move || {
                reader_loop(s, Box::new(pipes.stdout), done)
            })?;
            let s = shared.clone();
            spawn_thread(peer, "stderr", move || {
                stderr_loop(s, Box::new(pipes.stderr), done_tx)
            })?;
            let s = shared.clone();
            let p = process.clone();
            spawn_thread(peer, "wait", move || watch_process(s, p, done_rx))?;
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
                    "{log}: could not reap {noun} after failed start: {wait_err}"
                );
            }
            return Err(Error::Thread(err));
        }
        Ok(Self::new(shared))
    }

    /// Connects over arbitrary byte streams instead of a child process: the
    /// peer's output is read from `reader`, requests are written to `writer`.
    ///
    /// There is no stderr and no process to kill: [`Handler::exited`] gets no
    /// status and is called when `reader` ends or when the client shuts down,
    /// whichever comes first. The reader thread itself only ends when `reader`
    /// reports end of file.
    pub fn connect(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        peer: Peer,
        options: ConnectionOptions,
        handler: impl Handler,
    ) -> Result<Self, Error> {
        let (shared, outgoing) = new_shared(peer, None, options, Box::new(handler));
        // Never signalled for streams; only the process watcher listens.
        let (done_tx, _done_rx) = bounded::<()>(0);
        let started = (|| -> std::io::Result<()> {
            let s = shared.clone();
            spawn_thread(peer, "writer", move || {
                writer_loop(s, Box::new(writer), outgoing)
            })?;
            let s = shared.clone();
            spawn_thread(peer, "reader", move || {
                reader_loop(s, Box::new(reader), done_tx)
            })?;
            Ok(())
        })();
        if let Err(err) = started {
            shared.shutdown();
            return Err(Error::Thread(err));
        }
        Ok(Self::new(shared))
    }

    fn new(shared: Arc<Shared>) -> Self {
        Self {
            guard: Arc::new(ClientGuard { shared }),
        }
    }

    fn shared(&self) -> &Arc<Shared> {
        &self.guard.shared
    }

    /// Process id of the peer; `None` for a stream connection.
    pub fn pid(&self) -> Option<u32> {
        self.shared().process.as_ref().map(|process| process.pid())
    }

    /// Whether the connection no longer accepts requests (the peer exited,
    /// a pipe broke, or shutdown was requested).
    pub fn is_closed(&self) -> bool {
        self.shared().state.lock().closed
    }

    /// Sends a request and returns a handle for its response.
    ///
    /// The call itself never fails: errors (including a closed connection)
    /// are reported by the returned [`PendingResponse`], as `E`.
    pub fn request<P, R, E>(&self, method: &str, params: &P) -> PendingResponse<R, E>
    where
        P: Serialize + ?Sized,
    {
        let (sender, receiver) = bounded(1);
        let peer = self.shared().peer;
        let answer = move |result| {
            if sender.send(result).is_err() {
                // The caller dropped its `PendingResponse`: it does not
                // want the result, so there is nobody to tell.
                tracing::debug!("{peer}: response arrived for a dropped handle");
            }
        };
        match serde_json::to_value(params) {
            Ok(params) => {
                let late = answer.clone();
                if self.request_with(method, params, answer).is_err() {
                    late(Err(RpcError::connection_closed(peer)));
                }
            }
            Err(err) => answer(Err(RpcError::new(
                RpcError::INVALID_MESSAGE,
                format!("could not serialise parameters of `{method}`: {err}"),
            ))),
        }
        PendingResponse {
            receiver,
            peer,
            method: method.to_string(),
            marker: PhantomData,
        }
    }

    /// Sends a request and calls `done` with the answer, on the thread that reads, or with
    /// an error when the connection ends first. `done` must not wait.
    ///
    /// On a closed connection it fails with [`Error::Closed`] and never calls `done`.
    pub fn request_with(
        &self,
        method: &str,
        params: Value,
        done: impl FnOnce(Result<Value, RpcError>) + Send + 'static,
    ) -> Result<(), Error> {
        self.shared().start_request(method, params, Box::new(done))
    }

    /// Sends a notification.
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

    /// Ends the connection: closes the peer's stdin so it can exit cleanly,
    /// and kills it (with its process group) if it is still running after
    /// [`ConnectionOptions::shutdown_grace`].
    ///
    /// Does not block and may be called more than once. The end is announced
    /// by [`Handler::exited`]; use [`Client::wait_exited`] to wait for it.
    pub fn shutdown(&self) {
        self.shared().shutdown();
    }

    /// Waits until [`Handler::exited`] has returned, for at most `timeout`.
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
pub struct PendingResponse<R, E = Error> {
    receiver: Receiver<Result<Value, RpcError>>,
    peer: Peer,
    method: String,
    marker: PhantomData<fn() -> (R, E)>,
}

impl<R, E> fmt::Debug for PendingResponse<R, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingResponse")
            .field("method", &self.method)
            .finish()
    }
}

impl<R: DeserializeOwned, E: From<Error>> PendingResponse<R, E> {
    /// Blocks until the peer answers or the connection ends. Never hangs on
    /// a dead peer: a closed connection yields [`Error::Closed`].
    pub fn wait(self) -> Result<R, E> {
        let result = match self.receiver.recv() {
            Ok(result) => result,
            // The sender lives in the pending map until it is resolved, so
            // this only happens if the connection state was torn down.
            Err(_) => Err(RpcError::connection_closed(self.peer)),
        };
        self.decode(result)
    }

    /// Like [`PendingResponse::wait`], giving up with [`Error::Timeout`]
    /// after `timeout`. A response that arrives later is discarded.
    pub fn wait_timeout(self, timeout: Duration) -> Result<R, E> {
        let result = match self.receiver.recv_timeout(timeout) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => {
                return Err(E::from(Error::Timeout {
                    method: self.method,
                }));
            }
            Err(RecvTimeoutError::Disconnected) => {
                Err(RpcError::connection_closed(self.peer))
            }
        };
        self.decode(result)
    }

    fn decode(self, result: Result<Value, RpcError>) -> Result<R, E> {
        let value = result.map_err(Error::from)?;
        // Peers answer methods without a result with `null` or `{}`.
        R::deserialize(&value).map_err(|source| {
            E::from(Error::InvalidResponse {
                method: self.method,
                source,
            })
        })
    }
}

impl<R, E> PendingResponse<R, E> {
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
