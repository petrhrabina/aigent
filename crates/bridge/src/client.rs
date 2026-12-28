//! Runs the bridge. One thread owns the process; it starts it for the first request, shakes
//! hands with it and starts it again after it ended.

use std::{io, mem, path::PathBuf, sync::Arc, thread};

use crossbeam_channel::{Receiver, Sender, unbounded};
use jsonrpc::{
    Command, ConnectionOptions, ExitStatus, Handler, Peer, Responder, RpcError,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    method::Method,
    protocol::{
        Event, Initialize, Initialized, Notification, PROTOCOL_VERSION, Program,
        Request,
    },
};

/// What the log and the errors call the other side.
const BRIDGE: Peer = Peer {
    log: "bridge",
    noun: "bridge",
};

/// How the bridge is started when it does not run.
#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    pub command: Command,
    /// The absolute path of the project.
    pub workspace: PathBuf,
}

type Emit = Arc<dyn Fn(Event) + Send + Sync>;

/// The bridge of a workspace. Nothing here waits for it.
///
/// When it is dropped, the bridge is asked to end, and it is killed with what it started if it
/// has not ended after a grace period.
#[derive(Debug)]
pub struct Client {
    messages: Sender<Message>,
}

impl Client {
    /// The client introduces itself as `program`. Nothing is started yet. `emit` gets what
    /// happens; it is called from several threads, one at a time for what the bridge sends, and
    /// must not wait.
    pub fn new(
        program: Program,
        emit: impl Fn(Event) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let (messages, incoming) = unbounded();
        let owner = Owner {
            program,
            emit: Arc::new(emit),
            messages: messages.clone(),
            running: None,
        };
        thread::Builder::new()
            .name("bridge".to_string())
            .spawn(move || owner.run(incoming))?;
        Ok(Self { messages })
    }

    /// Sends `request`, and starts the bridge by `launch` before it when it does not run. The
    /// answer is an [`Event::Response`].
    pub fn send(&self, launch: Launch, request: Request) {
        self.tell(Message::Send(launch, request));
    }

    fn tell(&self, message: Message) {
        if self.messages.send(message).is_err() {
            // Only possible when the thread panicked.
            tracing::error!("bridge: the thread that runs the bridge is gone");
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.tell(Message::Stop);
    }
}

enum Message {
    Send(Launch, Request),
    /// The answer to `initialize`.
    Initialized(Result<Value, RpcError>),
    /// The bridge has ended; nothing else comes from it.
    Exited {
        status: Option<ExitStatus>,
        expected: bool,
    },
    Stop,
}

/// A bridge whose end was not told yet.
struct Running {
    rpc: jsonrpc::Client,
    stage: Stage,
    /// Came when it was ending already. The next one gets them.
    for_next: Vec<(Launch, Request)>,
}

enum Stage {
    /// `initialize` is not answered yet; the requests wait for that.
    Starting(Vec<Request>),
    Ready(Initialized),
    /// It cannot be used and was asked to end.
    Refused,
}

struct Owner {
    program: Program,
    emit: Emit,
    /// For what the threads of the connection have to tell.
    messages: Sender<Message>,
    running: Option<Running>,
}

impl Owner {
    fn run(mut self, incoming: Receiver<Message>) {
        for message in incoming {
            match message {
                Message::Send(launch, request) => self.send(launch, request),
                Message::Initialized(answer) => self.initialized(answer),
                Message::Exited { status, expected } => {
                    self.exited(status, expected)
                }
                Message::Stop => break,
            }
        }
        // The requests on their way are answered by the connection as it ends.
        if let Some(running) = self.running.take() {
            running.rpc.shutdown();
            let waiting = match running.stage {
                Stage::Starting(waiting) => waiting,
                Stage::Ready(_) | Stage::Refused => Vec::new(),
            };
            let for_next = running.for_next.into_iter().map(|(_, request)| request);
            self.refuse(
                waiting.into_iter().chain(for_next),
                "the bridge was stopped",
            );
        }
    }

    fn send(&mut self, launch: Launch, request: Request) {
        match &mut self.running {
            None => self.start(launch, request),
            Some(running) if running.rpc.is_closed() => {
                running.for_next.push((launch, request));
            }
            Some(running) => match &mut running.stage {
                Stage::Starting(waiting) => waiting.push(request),
                Stage::Ready(info) => {
                    forward(&running.rpc, info, &self.emit, request)
                }
                Stage::Refused => running.for_next.push((launch, request)),
            },
        }
    }

    fn start(&mut self, launch: Launch, request: Request) {
        let handler = Incoming {
            emit: self.emit.clone(),
            messages: self.messages.clone(),
        };
        let program = launch.command.program.display().to_string();
        let rpc = match jsonrpc::Client::spawn(
            &launch.command,
            BRIDGE,
            ConnectionOptions::default(),
            handler,
        ) {
            Ok(rpc) => rpc,
            Err(err) => {
                // A program that is not there is the user's to fix, not a fault of the
                // application.
                let message = match err {
                    jsonrpc::Error::Spawn { source, .. } => {
                        format!("could not start the bridge `{program}`: {source}")
                    }
                    err => format!("could not start the bridge: {err}"),
                };
                tracing::warn!("bridge: {message}");
                return self.refuse([request], &message);
            }
        };
        let hello = Initialize {
            protocol_version: PROTOCOL_VERSION,
            client: self.program.clone(),
            workspace: launch.workspace,
        };
        let messages = self.messages.clone();
        let sent = rpc.request_with(Initialize::NAME, json!(hello), move |answer| {
            tell(&messages, Message::Initialized(answer))
        });
        if let Err(err) = sent {
            // It has ended already, which is told right away.
            tracing::debug!("bridge: could not introduce Aigent: {err}");
        }
        self.running = Some(Running {
            rpc,
            stage: Stage::Starting(vec![request]),
            for_next: Vec::new(),
        });
    }

    fn initialized(&mut self, answer: Result<Value, RpcError>) {
        let Some(running) = &mut self.running else {
            return;
        };
        let answer = match answer {
            // How it ended is told by the exit, which comes next.
            Err(err) if err.is_connection_closed() => return,
            Err(err) => Err(format!("the bridge did not start: {err}")),
            Ok(value) => read_initialized(&value),
        };
        let stage = match answer {
            Ok(info) => {
                tracing::info!(
                    "bridge: {} {} offers {:?}",
                    info.server.name,
                    info.server.version,
                    info.services
                );
                Stage::Ready(info)
            }
            Err(message) => {
                tracing::warn!("bridge: {message}");
                running.rpc.shutdown();
                let before = mem::replace(&mut running.stage, Stage::Refused);
                if let Stage::Starting(waiting) = before {
                    self.refuse(waiting, &message);
                }
                return;
            }
        };
        let before = mem::replace(&mut running.stage, stage);
        if let (Stage::Starting(waiting), Stage::Ready(info)) =
            (before, &running.stage)
        {
            for request in waiting {
                forward(&running.rpc, info, &self.emit, request);
            }
        }
    }

    fn exited(&mut self, status: Option<ExitStatus>, expected: bool) {
        let Some(running) = self.running.take() else {
            return;
        };
        let how = status.map_or_else(String::new, |status| format!(" ({status})"));
        match running.stage {
            Stage::Starting(waiting) => {
                self.refuse(waiting, &format!("the bridge ended as it started{how}"))
            }
            Stage::Ready(_) if !expected => (self.emit)(Event::Exited {
                message: format!("The bridge ended unexpectedly{how}"),
            }),
            Stage::Ready(_) | Stage::Refused => {}
        }
        for (launch, request) in running.for_next {
            self.send(launch, request);
        }
    }

    /// Answers `requests`, which the bridge did not get, with an error.
    fn refuse(&self, requests: impl IntoIterator<Item = Request>, message: &str) {
        for request in requests {
            (self.emit)(Event::Response {
                id: request.id,
                result: Err(RpcError::new(RpcError::CONNECTION_CLOSED, message)),
            });
        }
    }
}

/// Sends `request` to a bridge that has introduced itself with `info`.
fn forward(
    rpc: &jsonrpc::Client,
    info: &Initialized,
    emit: &Emit,
    request: Request,
) {
    let Request { id, method, params } = request;
    if method == Initialize::NAME {
        let result = Ok(json!(info));
        return emit(Event::Response { id, result });
    }
    let answer = emit.clone();
    let sent = rpc.request_with(&method, params, move |result| {
        answer(Event::Response { id, result })
    });
    if sent.is_err() {
        // It ended just now.
        let result = Err(RpcError::connection_closed(BRIDGE));
        emit(Event::Response { id, result });
    }
}

/// How the bridge introduced itself, or why it cannot be used.
fn read_initialized(answer: &Value) -> Result<Initialized, String> {
    // Read alone: another version may have the rest in another shape.
    let version = &answer["protocolVersion"];
    if *version != PROTOCOL_VERSION {
        return Err(format!(
            "the bridge speaks version {version} of the protocol, Aigent needs version \
             {PROTOCOL_VERSION}"
        ));
    }
    Initialized::deserialize(answer)
        .map_err(|err| format!("the bridge did not introduce itself: {err}"))
}

fn tell(messages: &Sender<Message>, message: Message) {
    if messages.send(message).is_err() {
        tracing::debug!("bridge: the bridge ends after its client");
    }
}

/// Takes what the bridge sends.
struct Incoming {
    emit: Emit,
    messages: Sender<Message>,
}

impl Handler for Incoming {
    fn request(&self, method: &str, _params: Value, responder: Responder) {
        tracing::warn!("bridge: the request `{method}` is not supported");
        responder.method_not_found(method);
    }

    fn notification(&self, method: String, params: Value) {
        let message = json!({"method": method, "params": params});
        match Notification::deserialize(message) {
            Ok(notification) => {
                (self.emit)(Event::Notification(Box::new(notification)))
            }
            Err(err) => {
                tracing::warn!("bridge: dropping the notification `{method}`: {err}")
            }
        }
    }

    fn exited(&self, status: Option<ExitStatus>, expected: bool) {
        tell(&self.messages, Message::Exited { status, expected });
    }
}
