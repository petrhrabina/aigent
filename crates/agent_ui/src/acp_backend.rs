//! An agent that speaks the Agent Client Protocol as a [`ThreadBackend`]: its sessions look like
//! threads of the bridge.
//!
//! It is here until the bridge does all it did, then this file goes with the crate `agent`.
//! What the protocol has no word for is refused: a session is forgotten when the agent ends, so
//! there is no list of stored threads and none is loaded.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    path::PathBuf,
    rc::Rc,
    time::SystemTime,
};

use acp::{
    AvailableCommand, PermissionOutcome, PermissionRequestId, SessionId,
    SessionModeState, SessionUpdate,
};
use agent::{AgentBackend, AgentEvent, AgentStart, FailedRequest};
use bridge::{
    Ask, Done, Event, Method, Notification, RpcError,
    agent::{
        Archive, Cancel, Choice, Close, Load, New, Opened, Options, OptionsChanged,
        Permission, Prompt, Rename, SlashCommand, StatusChanged, Thread, ThreadList,
        ThreadStatus, Threads, Update,
    },
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{
    backend::{Answered, ThreadBackend},
    panel::AgentPanelData,
};

/// The error of the bridge for what could not be done.
const FAILED: i64 = -32000;
/// The error of the bridge for a thread it does not have.
const MISSING: i64 = -32001;
/// The error of the bridge for an account without a login.
const NOT_SIGNED_IN: i64 = -32003;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Connection {
    Stopped,
    Starting,
    Ready,
}

struct Session {
    thread: Thread,
    options: Options,
}

struct State {
    connection: Connection,
    /// Requests for a new thread, the oldest first. The agent makes one session at a time.
    creating: VecDeque<Answered>,
    /// The newest first.
    sessions: Vec<Session>,
    prompts: HashMap<SessionId, Answered>,
    last_question: u64,
    questions: HashMap<u64, PermissionRequestId>,
}

/// Runs the panel's requests with an ACP agent. Cheap to clone; all clones are the same.
#[derive(Clone)]
pub struct AcpBackend {
    agent: Rc<dyn AgentBackend>,
    cwd: PathBuf,
    state: Rc<RefCell<State>>,
}

impl std::fmt::Debug for AcpBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcpBackend").finish_non_exhaustive()
    }
}

impl AcpBackend {
    /// `agent` carries the requests to the owner of the agent. Its sessions are in `cwd`.
    pub fn new(agent: Rc<dyn AgentBackend>, cwd: PathBuf) -> Self {
        Self {
            agent,
            cwd,
            state: Rc::new(RefCell::new(State {
                connection: Connection::Stopped,
                creating: VecDeque::new(),
                sessions: Vec::new(),
                prompts: HashMap::new(),
                last_question: 0,
                questions: HashMap::new(),
            })),
        }
    }

    fn create(&self, done: Answered) {
        let (connection, others) = {
            let mut state = self.state.borrow_mut();
            let connection = state.connection;
            if connection == Connection::Stopped {
                state.connection = Connection::Starting;
            }
            state.creating.push_back(done);
            (connection, state.creating.len() - 1)
        };
        match connection {
            Connection::Stopped => {
                self.agent.start(AgentStart::new(self.cwd.clone()))
            }
            Connection::Ready if others == 0 => self.agent.new_session(),
            Connection::Ready | Connection::Starting => {}
        }
    }

    fn load(&self, load: &Load) -> Result<Value, RpcError> {
        let state = self.state.borrow();
        let known = state.sessions.iter().find(|of| of.thread.id == load.thread);
        match known {
            Some(session) => Ok(json!(Opened {
                thread: load.thread.clone(),
                options: Some(session.options.clone()),
            })),
            None => Err(RpcError::new(
                MISSING,
                "This agent does not remember a thread after it has ended. Start a new \
                 one.",
            )),
        }
    }

    /// Changes what is known about a session and returns the event that tells it.
    fn note(
        &self,
        id: &SessionId,
        change: impl FnOnce(&mut Thread),
    ) -> Option<Event> {
        let mut state = self.state.borrow_mut();
        let mut sessions = state.sessions.iter_mut();
        let thread = &mut sessions.find(|of| of.thread.id == *id)?.thread;
        change(thread);
        thread.updated_at = now();
        let title = Some(thread.title.clone()).filter(|title| !title.is_empty());
        Some(told(Notification::AgentStatus(StatusChanged {
            thread: id.clone(),
            cwd: thread.cwd.clone(),
            status: thread.status,
            title,
            updated_at: thread.updated_at.clone(),
        })))
    }

    fn change_options(
        &self,
        id: &SessionId,
        change: impl FnOnce(&mut Options),
    ) -> Option<Event> {
        let mut state = self.state.borrow_mut();
        let mut sessions = state.sessions.iter_mut();
        let options = &mut sessions.find(|of| of.thread.id == *id)?.options;
        change(options);
        Some(told(Notification::AgentOptions(OptionsChanged {
            thread: id.clone(),
            options: options.clone(),
        })))
    }

    fn end_prompt(
        &self,
        id: &SessionId,
        result: Result<Value, RpcError>,
        panel: &AgentPanelData,
    ) {
        let status = if result.is_ok() {
            ThreadStatus::Idle
        } else {
            ThreadStatus::Failed
        };
        // The panel was not told as the turn began: that was in the middle of its request. So a
        // list learns of the whole turn now.
        for status in [ThreadStatus::Working, status] {
            if let Some(event) = self.note(id, |thread| thread.status = status) {
                panel.handle_event(event);
            }
        }
        let done = self.state.borrow_mut().prompts.remove(id);
        if let Some(done) = done {
            done(result);
        }
    }

    /// Applies one event of the owner of the agent: `panel` is told what the bridge would tell.
    pub fn handle_event(&self, event: AgentEvent, panel: &AgentPanelData) {
        match event {
            AgentEvent::Started { agent_name, .. } => {
                tracing::debug!("agent_ui: {agent_name} runs");
            }
            AgentEvent::SessionCreated { session, modes, .. } => {
                self.session_created(session, modes)
            }
            AgentEvent::StartFailed { message } => {
                let creating = {
                    let mut state = self.state.borrow_mut();
                    state.connection = Connection::Stopped;
                    std::mem::take(&mut state.creating)
                };
                for done in creating {
                    done(Err(RpcError::new(FAILED, message.clone())));
                }
            }
            AgentEvent::RequestFailed { request, message } => match request {
                FailedRequest::Prompt { session } => {
                    let err = RpcError::new(FAILED, message);
                    self.end_prompt(&session, Err(err), panel);
                }
                FailedRequest::NewSession => {
                    let done = self.state.borrow_mut().creating.pop_front();
                    if let Some(done) = done {
                        done(Err(RpcError::new(FAILED, message)));
                    }
                    self.create_next();
                }
                // Usually the turn had ended meanwhile.
                FailedRequest::Cancel { .. }
                | FailedRequest::RespondPermission { .. } => {
                    tracing::warn!("agent_ui: {request:?} failed: {message}");
                }
            },
            AgentEvent::Acp(event) => self.handle_acp(event, panel),
        }
    }

    fn session_created(&self, id: SessionId, modes: Option<SessionModeState>) {
        let done = {
            let mut state = self.state.borrow_mut();
            state.connection = Connection::Ready;
            let options = options(modes);
            let session = Session {
                thread: Thread {
                    id: id.clone(),
                    title: String::new(),
                    cwd: self.cwd.clone(),
                    updated_at: now(),
                    status: ThreadStatus::Idle,
                    profile: None,
                },
                options: options.clone(),
            };
            state.sessions.insert(0, session);
            state.creating.pop_front().map(|done| (done, options))
        };
        if let Some((done, options)) = done {
            done(Ok(json!(Opened {
                thread: id,
                options: Some(options),
            })));
        }
        self.create_next();
    }

    fn create_next(&self) {
        let waits = !self.state.borrow().creating.is_empty();
        if waits {
            self.agent.new_session();
        }
    }

    fn handle_acp(&self, event: acp::Event, panel: &AgentPanelData) {
        let event = match event {
            acp::Event::SessionUpdate {
                session, update, ..
            } => match update {
                SessionUpdate::AvailableCommandsUpdate(update) => self
                    .change_options(&session, |options| {
                        options.commands =
                            update.available_commands.iter().map(command).collect();
                    }),
                SessionUpdate::CurrentModeUpdate(update) => {
                    self.change_options(&session, |options| {
                        options.mode = update.current_mode_id.to_string();
                    })
                }
                SessionUpdate::SessionInfoUpdate(info) => {
                    self.note(&session, |thread| {
                        if let Some(title) = info.title {
                            thread.title = title;
                        }
                    })
                }
                update => Some(told(Notification::AgentUpdate(Update {
                    thread: session,
                    update,
                    parent: None,
                }))),
            },
            acp::Event::PermissionRequest {
                request_id,
                session,
                tool_call,
                options,
                ..
            } => {
                let id = {
                    let mut state = self.state.borrow_mut();
                    state.last_question += 1;
                    let id = state.last_question;
                    state.questions.insert(id, request_id);
                    id
                };
                Some(Event::Asked {
                    id,
                    question: Ask::Permission(Box::new(Permission {
                        thread: session,
                        tool_call,
                        options,
                        parent: None,
                    })),
                })
            }
            acp::Event::PromptFinished { session, result } => {
                let result = result.map(|response| json!(response)).map_err(|err| {
                    if err.is_auth_required() {
                        RpcError::new(NOT_SIGNED_IN, err.message)
                    } else {
                        err
                    }
                });
                self.end_prompt(&session, result, panel);
                None
            }
            acp::Event::Notification { .. } | acp::Event::Stderr(_) => None,
            acp::Event::Exited { status, expected } => {
                let creating = {
                    let mut state = self.state.borrow_mut();
                    state.connection = Connection::Stopped;
                    state.sessions.clear();
                    state.questions.clear();
                    std::mem::take(&mut state.creating)
                };
                for done in creating {
                    done(Err(RpcError::new(
                        RpcError::CONNECTION_CLOSED,
                        "the agent ended as it started",
                    )));
                }
                let how =
                    status.map_or_else(String::new, |status| format!(" ({status})"));
                (!expected).then(|| Event::Exited {
                    message: format!("The agent ended unexpectedly{how}"),
                })
            }
        };
        if let Some(event) = event {
            panel.handle_event(event);
        }
    }
}

impl ThreadBackend for AcpBackend {
    fn request(&self, method: &'static str, params: Value, done: Answered) {
        let answer = match method {
            New::NAME => return self.create(done),
            Prompt::NAME => match read::<Prompt>(params) {
                Ok(prompt) => {
                    let title = prompt
                        .content
                        .iter()
                        .find_map(|block| block.as_text()?.lines().next())
                        .unwrap_or_default()
                        .to_string();
                    self.note(&prompt.thread, |thread| {
                        thread.status = ThreadStatus::Working;
                        if thread.title.is_empty() {
                            thread.title = title;
                        }
                    });
                    self.state
                        .borrow_mut()
                        .prompts
                        .insert(prompt.thread.clone(), done);
                    return self.agent.prompt(prompt.thread, prompt.content);
                }
                Err(err) => Err(err),
            },
            Cancel::NAME => read::<Cancel>(params).map(|cancel| {
                self.agent.cancel(cancel.thread);
                json!(Done {})
            }),
            Load::NAME => read::<Load>(params).and_then(|load| self.load(&load)),
            Threads::NAME => read::<Threads>(params).map(|of| {
                let state = self.state.borrow();
                let threads = state.sessions.iter().map(|of| &of.thread);
                let is_listed = |thread: &&Thread| {
                    !thread.title.is_empty() && thread.cwd == of.cwd
                };
                json!(ThreadList {
                    threads: threads.filter(is_listed).cloned().collect(),
                    next_cursor: None,
                })
            }),
            Rename::NAME => read::<Rename>(params).map(|rename| {
                self.note(&rename.thread, |thread| thread.title = rename.title);
                json!(Done {})
            }),
            // The agent has no way to end a session; it ends with the agent.
            Archive::NAME => {
                read::<Archive>(params).map(|archive| self.forget(&archive.thread))
            }
            Close::NAME => {
                read::<Close>(params).map(|close| self.forget(&close.thread))
            }
            other => Err(RpcError::new(
                RpcError::METHOD_NOT_FOUND,
                format!("This agent cannot do `{other}`"),
            )),
        };
        done(answer);
    }

    fn answer(&self, id: u64, answer: Value) {
        let request = self.state.borrow_mut().questions.remove(&id);
        let (Some(request), Ok(outcome)) =
            (request, read::<PermissionOutcome>(answer))
        else {
            tracing::warn!("agent_ui: the agent did not ask {id}");
            return;
        };
        self.agent.respond_permission(request, outcome);
    }
}

impl AcpBackend {
    fn forget(&self, id: &SessionId) -> Value {
        let mut state = self.state.borrow_mut();
        state.sessions.retain(|of| of.thread.id != *id);
        json!(Done {})
    }
}

fn read<T: DeserializeOwned>(value: Value) -> Result<T, RpcError> {
    serde_json::from_value(value)
        .map_err(|err| RpcError::new(RpcError::INVALID_PARAMS, err.to_string()))
}

fn told(notification: Notification) -> Event {
    Event::Notification(Box::new(notification))
}

/// The options of a session. The agent chooses the model itself.
fn options(modes: Option<SessionModeState>) -> Options {
    let (mode, modes) = modes.map_or_else(Default::default, |modes| {
        let choices = modes.available_modes.into_iter().map(|mode| Choice {
            id: mode.id.to_string(),
            name: mode.name,
            description: mode.description,
        });
        (modes.current_mode_id.to_string(), choices.collect())
    });
    Options {
        models: Vec::new(),
        model: String::new(),
        efforts: Vec::new(),
        effort: None,
        modes,
        mode,
        commands: Vec::new(),
    }
}

fn command(command: &AvailableCommand) -> SlashCommand {
    let hint = command.input.as_ref().and_then(|input| input.get("hint"));
    SlashCommand {
        name: command.name.clone(),
        description: command.description.clone(),
        argument_hint: hint.and_then(Value::as_str).map(str::to_string),
    }
}

/// The time as the bridge writes it.
fn now() -> String {
    let now: chrono::DateTime<chrono::Utc> = SystemTime::now().into();
    now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
