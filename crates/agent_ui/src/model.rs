//! The state of the agent panel: connection, thread and transcript.
//!
//! [`AgentPanelData`] holds reactive signals but needs no view and no
//! window: feed it [`AgentEvent`]s with [`AgentPanelData::handle_event`] and
//! read the signals or [`AgentPanelData::snapshot`].

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use acp::{
    AvailableCommand, ContentBlock, ExitStatus, PermissionOption,
    PermissionOptionId, PermissionOutcome, PermissionRequestId, PlanEntry,
    SessionId, SessionModeState, SessionUpdate, StopReason, ToolCall, ToolCallId,
    ToolCallUpdate, UsageUpdate,
};
use agent::{AgentBackend, AgentEvent, AgentStart, FailedRequest};
use floem::{
    prelude::Timer,
    reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
};
use serde_json::Value;

use crate::input::InputHandle;

/// Default for [`AgentPanelOptions::coalesce`].
pub(crate) const DEFAULT_COALESCE: Duration = Duration::from_millis(30);

/// Default for [`AgentPanelOptions::stderr_capacity`].
pub(crate) const DEFAULT_STDERR_CAPACITY: usize = 200;

/// How many events for a session that is still being created are kept.
const MAX_STASHED_EVENTS: usize = 256;

/// The state of the connection to the agent.
#[derive(Debug, Clone, PartialEq)]
pub enum ConnectionState {
    /// Nothing was started yet.
    Idle,
    /// The agent is being started; no session exists yet.
    Starting,
    /// The agent runs. A session exists unless a new one is being created
    /// (see [`AgentPanelData::session`]).
    Ready,
    /// The agent could not be started.
    Failed {
        /// What went wrong, for the user.
        message: String,
    },
    /// The agent process is gone.
    Exited {
        /// `true` when the panel asked for it ([`AgentPanelData::stop`]).
        expected: bool,
        /// How the process ended, when known.
        status: Option<ExitStatus>,
    },
}

/// Whether a turn is in progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnState {
    /// The agent waits for a prompt.
    Idle,
    /// The agent works on a prompt.
    Running,
}

/// Stable identifier of a transcript entry, unique within a panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryId(pub u64);

/// Text that grows while the agent streams it.
#[derive(Debug, Clone, Copy)]
pub struct StreamedText {
    /// The text received so far (Markdown for agent messages).
    pub text: RwSignal<String>,
    /// `true` until the message is complete.
    pub streaming: RwSignal<bool>,
}

/// A block of the agent's reasoning.
#[derive(Debug, Clone, Copy)]
pub struct ThoughtEntry {
    /// The streamed text.
    pub content: StreamedText,
    /// Whether the body is hidden. Set when the thought is complete; the
    /// user can toggle it.
    pub collapsed: RwSignal<bool>,
}

/// What the user decided about a permission request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionState {
    /// Waiting for the user.
    Pending,
    /// The user picked this option.
    Selected(PermissionOptionId),
    /// The turn was cancelled or ended before the user chose.
    Cancelled,
}

/// A permission request shown on its tool call card.
#[derive(Debug, Clone, PartialEq)]
pub struct PermissionRequest {
    /// Handle for answering.
    pub request_id: PermissionRequestId,
    /// The choices offered by the agent.
    pub options: Vec<PermissionOption>,
    /// Whether and how it was answered.
    pub state: PermissionState,
}

impl PermissionRequest {
    /// The option the user picked, if any.
    pub fn selected_option(&self) -> Option<&PermissionOption> {
        match &self.state {
            PermissionState::Selected(id) => {
                self.options.iter().find(|option| &option.option_id == id)
            }
            _ => None,
        }
    }
}

/// A tool call card.
#[derive(Debug, Clone)]
pub struct ToolCallEntry {
    /// Identifier of the tool call within the session.
    pub tool_call_id: ToolCallId,
    /// The tool call with every update merged in.
    pub call: RwSignal<ToolCall>,
    /// The permission request bound to this tool call, if there was one.
    pub permission: RwSignal<Option<PermissionRequest>>,
    /// Whether the card shows its content. View state, kept here so it
    /// survives a rebuild of the view.
    pub expanded: RwSignal<bool>,
}

/// What a transcript entry is.
#[derive(Debug, Clone)]
pub enum EntryKind {
    /// A message of the user.
    User(StreamedText),
    /// A message of the agent.
    Assistant(StreamedText),
    /// Reasoning of the agent.
    Thought(ThoughtEntry),
    /// A tool call.
    ToolCall(ToolCallEntry),
    /// The agent's plan; replaced as a whole by later plan updates of the
    /// same turn.
    Plan(RwSignal<Vec<PlanEntry>>),
    /// The turn ended for a reason other than `end_turn`.
    TurnEnd(StopReason),
    /// Something failed.
    Error(String),
}

/// One row of the transcript.
#[derive(Debug, Clone)]
pub struct Entry {
    /// Stable key of the entry.
    pub id: EntryId,
    /// The content.
    pub kind: EntryKind,
}

/// A plain copy of an [`Entry`], for assertions and diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub enum EntrySnapshot {
    /// A message of the user.
    User(String),
    /// A message of the agent.
    Assistant {
        /// The text so far.
        text: String,
        /// Still streaming.
        streaming: bool,
    },
    /// Reasoning of the agent.
    Thought {
        /// The text so far.
        text: String,
        /// Still streaming.
        streaming: bool,
        /// Body hidden.
        collapsed: bool,
    },
    /// A tool call.
    ToolCall {
        /// The merged tool call.
        call: Box<ToolCall>,
        /// Its permission request, if any.
        permission: Option<PermissionRequest>,
    },
    /// The plan.
    Plan(Vec<PlanEntry>),
    /// The turn ended for a reason other than `end_turn`.
    TurnEnd(StopReason),
    /// Something failed.
    Error(String),
}

/// Settings of an [`AgentPanelData`].
#[derive(Debug, Clone)]
pub struct AgentPanelOptions {
    /// Working directory of the sessions; must be absolute.
    pub cwd: PathBuf,
    /// Streamed text is written to its signal at most once per this
    /// interval. `None` writes every chunk at once: use it without a running
    /// floem application (the interval needs the application's timers).
    pub coalesce: Option<Duration>,
    /// How many lines of the agent's stderr are kept for diagnostics.
    pub stderr_capacity: usize,
}

impl AgentPanelOptions {
    /// Options for sessions in `cwd` with the default coalescing interval.
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: cwd.into(),
            coalesce: Some(DEFAULT_COALESCE),
            stderr_capacity: DEFAULT_STDERR_CAPACITY,
        }
    }

    /// The same options without coalescing, for use without an application.
    pub fn immediate(mut self) -> Self {
        self.coalesce = None;
        self
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StreamKind {
    User,
    Assistant,
    Thought,
}

/// The entry that currently receives streamed text.
struct Streaming {
    kind: StreamKind,
    message_id: Option<String>,
    content: StreamedText,
    collapsed: Option<RwSignal<bool>>,
    /// Text that has arrived but is not in the signal yet.
    pending: String,
}

struct Inner {
    next_entry_id: u64,
    /// Owner of the signals of the current thread's entries.
    thread_scope: Scope,
    /// The previous thread's scope, disposed when the next thread starts: by
    /// then no view reads its signals any more.
    retired_scope: Option<Scope>,
    streaming: Option<Streaming>,
    flush_scheduled: bool,
    tool_calls: HashMap<ToolCallId, ToolCallEntry>,
    permissions: HashMap<PermissionRequestId, RwSignal<Option<PermissionRequest>>>,
    /// The plan entry of the running turn.
    turn_plan: Option<RwSignal<Vec<PlanEntry>>>,
    /// A session was requested and has not been created yet.
    awaiting_session: bool,
    /// Events that arrived for a session before its `SessionCreated`.
    stash: Vec<acp::Event>,
    /// [`AgentPanelData::stop`] was called and the agent has not exited yet.
    stopping: bool,
    stderr: VecDeque<String>,
    input: Option<InputHandle>,
}

/// The model of the agent panel. Cheap to clone; all clones share the state.
///
/// Must be created and used on the UI thread.
#[derive(Clone)]
pub struct AgentPanelData {
    /// State of the connection to the agent.
    pub connection: RwSignal<ConnectionState>,
    /// Name of the agent, known once it has started.
    pub agent_name: RwSignal<Option<String>>,
    /// ACP protocol version the agent chose.
    pub protocol: RwSignal<Option<u16>>,
    /// The session of the current thread; `None` until it is created.
    pub session: RwSignal<Option<SessionId>>,
    /// Title of the session, when the agent reports one.
    pub session_title: RwSignal<Option<String>>,
    /// Whether a turn is running.
    pub turn: RwSignal<TurnState>,
    /// `true` from [`AgentPanelData::cancel`] until the turn has ended.
    pub cancelling: RwSignal<bool>,
    /// The transcript, oldest entry first.
    pub entries: RwSignal<Vec<Entry>>,
    /// Latest context window usage.
    pub usage: RwSignal<Option<UsageUpdate>>,
    /// Slash commands the agent offers (not used by the views yet).
    pub commands: RwSignal<Vec<AvailableCommand>>,
    /// Session modes (not used by the views yet).
    pub modes: RwSignal<Option<SessionModeState>>,
    /// Session configuration options as raw protocol objects (not used by
    /// the views yet).
    pub config_options: RwSignal<Vec<Value>>,
    scope: Scope,
    options: Rc<AgentPanelOptions>,
    backend: Rc<dyn AgentBackend>,
    inner: Rc<RefCell<Inner>>,
}

impl std::fmt::Debug for AgentPanelData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentPanelData")
            .field("connection", &self.connection.get_untracked())
            .field("session", &self.session.get_untracked())
            .field("turn", &self.turn.get_untracked())
            .finish_non_exhaustive()
    }
}

impl AgentPanelData {
    /// Creates the model. Its signals live in `cx`; nothing is started.
    pub fn new(
        cx: Scope,
        backend: Rc<dyn AgentBackend>,
        options: AgentPanelOptions,
    ) -> Self {
        let stderr_capacity = options.stderr_capacity;
        Self {
            connection: cx.create_rw_signal(ConnectionState::Idle),
            agent_name: cx.create_rw_signal(None),
            protocol: cx.create_rw_signal(None),
            session: cx.create_rw_signal(None),
            session_title: cx.create_rw_signal(None),
            turn: cx.create_rw_signal(TurnState::Idle),
            cancelling: cx.create_rw_signal(false),
            entries: cx.create_rw_signal(Vec::new()),
            usage: cx.create_rw_signal(None),
            commands: cx.create_rw_signal(Vec::new()),
            modes: cx.create_rw_signal(None),
            config_options: cx.create_rw_signal(Vec::new()),
            scope: cx,
            options: Rc::new(options),
            backend,
            inner: Rc::new(RefCell::new(Inner {
                next_entry_id: 0,
                thread_scope: cx.create_child(),
                retired_scope: None,
                streaming: None,
                flush_scheduled: false,
                tool_calls: HashMap::new(),
                permissions: HashMap::new(),
                turn_plan: None,
                awaiting_session: false,
                stash: Vec::new(),
                stopping: false,
                stderr: VecDeque::with_capacity(stderr_capacity.min(1024)),
                input: None,
            })),
        }
    }

    /// The scope the model was created in.
    pub fn scope(&self) -> Scope {
        self.scope
    }

    /// The options the model was created with.
    pub fn options(&self) -> &AgentPanelOptions {
        &self.options
    }

    // -- commands of the user ------------------------------------------------

    /// Starts the agent (or starts it again after a failure or an exit) and
    /// clears the transcript. Does nothing while it is starting or running.
    pub fn start(&self) {
        if matches!(
            self.connection.get_untracked(),
            ConnectionState::Starting | ConnectionState::Ready
        ) {
            tracing::debug!("agent_ui: start ignored, the agent is already up");
            return;
        }
        self.reset_thread();
        {
            let mut inner = self.inner.borrow_mut();
            inner.awaiting_session = true;
            inner.stopping = false;
        }
        self.connection.set(ConnectionState::Starting);
        self.backend
            .start(AgentStart::new(self.options.cwd.clone()));
    }

    /// Shuts the agent down. The state becomes
    /// [`ConnectionState::Exited`] when it is gone.
    pub fn stop(&self) {
        if !matches!(
            self.connection.get_untracked(),
            ConnectionState::Starting | ConnectionState::Ready
        ) {
            return;
        }
        self.inner.borrow_mut().stopping = true;
        self.backend.stop();
    }

    /// Whether a prompt can be sent now: the agent is ready, a session
    /// exists and no turn is running. Reactive.
    pub fn can_send(&self) -> bool {
        self.connection.get() == ConnectionState::Ready
            && self.session.with(Option::is_some)
            && self.turn.get() == TurnState::Idle
    }

    fn can_send_untracked(&self) -> bool {
        self.connection.get_untracked() == ConnectionState::Ready
            && self.session.with_untracked(Option::is_some)
            && self.turn.get_untracked() == TurnState::Idle
    }

    /// Sends `text` as the next user message. Returns `false`, doing
    /// nothing, when the text is blank or [`AgentPanelData::can_send`] is
    /// `false` (there is no queue: a prompt cannot be sent during a turn).
    pub fn send(&self, text: &str) -> bool {
        let text = text.trim();
        if text.is_empty() || !self.can_send_untracked() {
            return false;
        }
        let Some(session) = self.session.get_untracked() else {
            return false;
        };
        self.close_stream();
        self.inner.borrow_mut().turn_plan = None;
        let content = self.new_streamed(text.to_string(), false);
        self.push(EntryKind::User(content));
        self.cancelling.set(false);
        self.turn.set(TurnState::Running);
        self.backend.prompt(session, vec![ContentBlock::text(text)]);
        true
    }

    /// Installs the text input [`AgentPanelData::submit`] reads from. The
    /// panel view does this with the input it shows.
    pub fn set_input(&self, input: InputHandle) {
        self.inner.borrow_mut().input = Some(input);
    }

    /// The installed text input, if any.
    pub fn input(&self) -> Option<InputHandle> {
        self.inner.borrow().input.clone()
    }

    /// Sends the text of the input and clears it. Returns whether a prompt
    /// was sent.
    pub fn submit(&self) -> bool {
        let Some(input) = self.input() else {
            tracing::debug!("agent_ui: submit without an input");
            return false;
        };
        let text = Effect::untrack(|| (input.text)());
        if !self.send(&text) {
            return false;
        }
        (input.clear)();
        (input.focus)();
        true
    }

    /// Key handling for Enter in the input. Returns `true` when the key was
    /// consumed: plain Enter submits (and is consumed even when nothing
    /// could be sent); Shift+Enter is left to the input, which inserts a
    /// line break.
    pub fn on_enter(&self, shift: bool) -> bool {
        if shift {
            return false;
        }
        self.submit();
        true
    }

    /// Key handling for Escape in the panel: cancels the running turn.
    /// Returns `true` when there was one.
    pub fn on_escape(&self) -> bool {
        if self.turn.get_untracked() != TurnState::Running {
            return false;
        }
        self.cancel();
        true
    }

    /// Asks the agent to stop the running turn. Pending permission requests
    /// are dismissed at once; the turn ends when the agent confirms.
    pub fn cancel(&self) {
        if self.turn.get_untracked() != TurnState::Running {
            return;
        }
        let Some(session) = self.session.get_untracked() else {
            return;
        };
        // The ACP client answers every pending permission request of the
        // session with `cancelled` as part of `session/cancel`.
        self.dismiss_permissions();
        self.cancelling.set(true);
        self.backend.cancel(session);
    }

    /// Answers a pending permission request with one of its options.
    /// Returns `false` when the request is unknown or already answered.
    pub fn respond_permission(
        &self,
        request_id: PermissionRequestId,
        option_id: PermissionOptionId,
    ) -> bool {
        let signal = self.inner.borrow().permissions.get(&request_id).copied();
        let Some(signal) = signal else {
            tracing::warn!("agent_ui: unknown permission request {request_id}");
            return false;
        };
        let pending = signal.with_untracked(|request| {
            request.as_ref().is_some_and(|request| {
                request.state == PermissionState::Pending
                    && request
                        .options
                        .iter()
                        .any(|option| option.option_id == option_id)
            })
        });
        if !pending {
            tracing::debug!(
                "agent_ui: permission request {request_id} is not pending or \
                 has no option {option_id}"
            );
            return false;
        }
        signal.update(|request| {
            if let Some(request) = request {
                request.state = PermissionState::Selected(option_id.clone());
            }
        });
        self.backend
            .respond_permission(request_id, PermissionOutcome::selected(option_id));
        true
    }

    /// Starts a new thread: a new session with an empty transcript. The
    /// previous transcript is dropped; a running turn is cancelled first.
    /// Does nothing unless the agent is ready.
    pub fn new_thread(&self) {
        if self.connection.get_untracked() != ConnectionState::Ready {
            return;
        }
        self.cancel();
        self.reset_thread();
        self.inner.borrow_mut().awaiting_session = true;
        self.backend.new_session();
    }

    // -- diagnostics ---------------------------------------------------------

    /// The most recent lines the agent wrote to its stderr, oldest first.
    pub fn stderr_lines(&self) -> Vec<String> {
        self.inner.borrow().stderr.iter().cloned().collect()
    }

    /// A plain copy of the transcript. Text that is still being coalesced
    /// is included.
    pub fn snapshot(&self) -> Vec<EntrySnapshot> {
        self.flush();
        self.entries.with_untracked(|entries| {
            entries
                .iter()
                .map(|entry| match &entry.kind {
                    EntryKind::User(content) => {
                        EntrySnapshot::User(content.text.get_untracked())
                    }
                    EntryKind::Assistant(content) => EntrySnapshot::Assistant {
                        text: content.text.get_untracked(),
                        streaming: content.streaming.get_untracked(),
                    },
                    EntryKind::Thought(thought) => EntrySnapshot::Thought {
                        text: thought.content.text.get_untracked(),
                        streaming: thought.content.streaming.get_untracked(),
                        collapsed: thought.collapsed.get_untracked(),
                    },
                    EntryKind::ToolCall(tool) => EntrySnapshot::ToolCall {
                        call: Box::new(tool.call.get_untracked()),
                        permission: tool.permission.get_untracked(),
                    },
                    EntryKind::Plan(plan) => {
                        EntrySnapshot::Plan(plan.get_untracked())
                    }
                    EntryKind::TurnEnd(reason) => {
                        EntrySnapshot::TurnEnd(reason.clone())
                    }
                    EntryKind::Error(message) => {
                        EntrySnapshot::Error(message.clone())
                    }
                })
                .collect()
        })
    }

    // -- events ----------------------------------------------------------------

    /// Applies one event from the owner of the agent connection.
    pub fn handle_event(&self, event: AgentEvent) {
        match event {
            AgentEvent::Started {
                agent_name,
                protocol,
            } => {
                self.agent_name.set(Some(agent_name));
                self.protocol.set(Some(protocol));
            }
            AgentEvent::SessionCreated {
                session,
                modes,
                config_options,
            } => self.session_created(session, modes, config_options),
            AgentEvent::StartFailed { message } => {
                if self.inner.borrow().stopping {
                    // The user stopped the agent while it was starting; the
                    // `Exited` event that follows says so.
                    tracing::debug!(
                        "agent_ui: start failed while stopping: {message}"
                    );
                    return;
                }
                self.end_turn();
                self.inner.borrow_mut().awaiting_session = false;
                self.session.set(None);
                self.connection.set(ConnectionState::Failed { message });
            }
            AgentEvent::RequestFailed { request, message } => {
                self.request_failed(request, message)
            }
            AgentEvent::Acp(event) => self.handle_acp(event),
        }
    }

    /// Applies several events in order.
    pub fn handle_events(&self, events: impl IntoIterator<Item = AgentEvent>) {
        for event in events {
            self.handle_event(event);
        }
    }

    fn session_created(
        &self,
        session: SessionId,
        modes: Option<SessionModeState>,
        config_options: Vec<Value>,
    ) {
        let stash = {
            let mut inner = self.inner.borrow_mut();
            inner.awaiting_session = false;
            std::mem::take(&mut inner.stash)
        };
        self.modes.set(modes);
        self.config_options.set(config_options);
        self.session.set(Some(session));
        self.connection.set(ConnectionState::Ready);
        for event in stash {
            self.handle_acp(event);
        }
    }

    fn request_failed(&self, request: FailedRequest, message: String) {
        match request {
            FailedRequest::Prompt { session } => {
                if !self.is_current(&session) {
                    return;
                }
                self.push_error(format!("The message could not be sent: {message}"));
                self.end_turn();
            }
            FailedRequest::NewSession => {
                self.inner.borrow_mut().awaiting_session = false;
                self.push_error(format!(
                    "A new thread could not be created: {message}"
                ));
            }
            FailedRequest::Cancel { session } => {
                if self.is_current(&session) {
                    self.cancelling.set(false);
                    self.push_error(format!(
                        "The turn could not be cancelled: {message}"
                    ));
                }
            }
            FailedRequest::RespondPermission { request_id } => {
                // Usually the request was answered by a cancel meanwhile.
                tracing::warn!(
                    "agent_ui: permission request {request_id} could not be \
                     answered: {message}"
                );
            }
        }
    }

    fn is_current(&self, session: &SessionId) -> bool {
        self.session
            .with_untracked(|current| current.as_ref() == Some(session))
    }

    /// Handles an event of a session that is not the current one: kept for
    /// later while a session is being created, ignored otherwise.
    fn stash_or_ignore(&self, session: SessionId, event: acp::Event) {
        let mut inner = self.inner.borrow_mut();
        if inner.awaiting_session && self.session.with_untracked(Option::is_none) {
            if inner.stash.len() < MAX_STASHED_EVENTS {
                inner.stash.push(event);
            } else {
                tracing::warn!(
                    "agent_ui: too many events before the session was \
                     created, dropping one of session {session}"
                );
            }
            return;
        }
        drop(inner);
        tracing::debug!("agent_ui: ignoring event of session {session}");
        if let acp::Event::PermissionRequest { request_id, .. } = event {
            // Nobody will ever answer it: do not leave the agent waiting.
            self.backend
                .respond_permission(request_id, PermissionOutcome::Cancelled);
        }
    }

    fn handle_acp(&self, event: acp::Event) {
        let foreign = match &event {
            acp::Event::SessionUpdate { session, .. }
            | acp::Event::PermissionRequest { session, .. }
            | acp::Event::PromptFinished { session, .. } => {
                (!self.is_current(session)).then(|| session.clone())
            }
            _ => None,
        };
        if let Some(session) = foreign {
            self.stash_or_ignore(session, event);
            return;
        }
        match event {
            acp::Event::SessionUpdate { update, .. } => self.session_update(update),
            acp::Event::PermissionRequest {
                request_id,
                tool_call,
                options,
                ..
            } => self.permission_requested(request_id, tool_call, options),
            acp::Event::PromptFinished { result, .. } => {
                self.prompt_finished(result)
            }
            acp::Event::Notification { method, .. } => {
                tracing::debug!("agent_ui: ignoring notification `{method}`");
            }
            acp::Event::Stderr(line) => {
                let mut inner = self.inner.borrow_mut();
                if self.options.stderr_capacity == 0 {
                    return;
                }
                while inner.stderr.len() >= self.options.stderr_capacity {
                    inner.stderr.pop_front();
                }
                inner.stderr.push_back(line);
            }
            acp::Event::Exited { status, expected } => self.exited(status, expected),
        }
    }

    fn session_update(&self, update: SessionUpdate) {
        match update {
            SessionUpdate::UserMessageChunk(chunk) => {
                self.append_chunk(StreamKind::User, chunk.message_id, &chunk.content)
            }
            SessionUpdate::AgentMessageChunk(chunk) => self.append_chunk(
                StreamKind::Assistant,
                chunk.message_id,
                &chunk.content,
            ),
            SessionUpdate::AgentThoughtChunk(chunk) => self.append_chunk(
                StreamKind::Thought,
                chunk.message_id,
                &chunk.content,
            ),
            SessionUpdate::ToolCall(call) => {
                let existing = self
                    .inner
                    .borrow()
                    .tool_calls
                    .get(&call.tool_call_id)
                    .cloned();
                match existing {
                    Some(entry) => entry.call.set(call),
                    None => {
                        self.push_tool_call(call);
                    }
                }
            }
            SessionUpdate::ToolCallUpdate(update) => {
                self.apply_tool_update(&update);
            }
            SessionUpdate::Plan(plan) => {
                let existing = self.inner.borrow().turn_plan;
                match existing {
                    Some(signal) => signal.set(plan.entries),
                    None => {
                        self.close_stream();
                        let signal =
                            self.thread_scope().create_rw_signal(plan.entries);
                        self.inner.borrow_mut().turn_plan = Some(signal);
                        self.push(EntryKind::Plan(signal));
                    }
                }
            }
            SessionUpdate::AvailableCommandsUpdate(update) => {
                self.commands.set(update.available_commands)
            }
            SessionUpdate::CurrentModeUpdate(update) => {
                self.modes.update(|modes| match modes {
                    Some(modes) => modes.current_mode_id = update.current_mode_id,
                    None => {
                        *modes = Some(SessionModeState {
                            current_mode_id: update.current_mode_id,
                            available_modes: Vec::new(),
                            meta: None,
                        })
                    }
                })
            }
            SessionUpdate::ConfigOptionUpdate(update) => {
                self.config_options.set(update.config_options)
            }
            SessionUpdate::UsageUpdate(usage) => self.usage.set(Some(usage)),
            SessionUpdate::SessionInfoUpdate(info) => {
                if let Some(title) = info.title {
                    self.session_title.set(Some(title));
                }
            }
            SessionUpdate::Unknown(value) => {
                tracing::debug!(
                    "agent_ui: ignoring unknown session update {:?}",
                    value.get(SessionUpdate::TAG)
                );
            }
        }
    }

    fn permission_requested(
        &self,
        request_id: PermissionRequestId,
        tool_call: ToolCallUpdate,
        options: Vec<PermissionOption>,
    ) {
        let entry = self.apply_tool_update(&tool_call);
        // A second request for the same tool call replaces the first, which
        // can no longer be answered from the card.
        let previous = entry.permission.get_untracked();
        if let Some(previous) = previous
            && previous.state == PermissionState::Pending
        {
            tracing::warn!(
                "agent_ui: permission request {} superseded by {request_id}",
                previous.request_id
            );
            self.inner
                .borrow_mut()
                .permissions
                .remove(&previous.request_id);
            self.backend.respond_permission(
                previous.request_id,
                PermissionOutcome::Cancelled,
            );
        }
        self.inner
            .borrow_mut()
            .permissions
            .insert(request_id, entry.permission);
        entry.permission.set(Some(PermissionRequest {
            request_id,
            options,
            state: PermissionState::Pending,
        }));
    }

    fn prompt_finished(&self, result: Result<acp::PromptResponse, acp::RpcError>) {
        self.close_stream();
        self.dismiss_permissions();
        match result {
            Ok(response) => {
                if response.stop_reason != StopReason::EndTurn {
                    self.push(EntryKind::TurnEnd(response.stop_reason));
                }
            }
            Err(err) if err.is_connection_closed() => {
                if self.inner.borrow().stopping {
                    self.push(EntryKind::TurnEnd(StopReason::Cancelled));
                } else {
                    self.push_error(
                        "The agent stopped before the turn was finished."
                            .to_string(),
                    );
                }
            }
            Err(err) if err.is_auth_required() => self.push_error(format!(
                "The agent needs authentication: {}. Log in with the agent's \
                 own command line tool and try again.",
                err.message
            )),
            Err(err) => {
                self.push_error(format!("The agent reported an error: {err}"))
            }
        }
        self.end_turn();
    }

    fn exited(&self, status: Option<ExitStatus>, expected: bool) {
        self.close_stream();
        self.dismiss_permissions();
        self.end_turn();
        {
            let mut inner = self.inner.borrow_mut();
            inner.awaiting_session = false;
            inner.stopping = false;
            inner.stash.clear();
        }
        self.session.set(None);
        if matches!(
            self.connection.get_untracked(),
            ConnectionState::Failed { .. }
        ) {
            // The start already failed; the exit is its consequence.
            tracing::debug!("agent_ui: agent exited after a failed start");
            return;
        }
        self.connection
            .set(ConnectionState::Exited { expected, status });
    }

    // -- transcript ------------------------------------------------------------

    fn thread_scope(&self) -> Scope {
        self.inner.borrow().thread_scope
    }

    fn new_streamed(&self, text: String, streaming: bool) -> StreamedText {
        let scope = self.thread_scope();
        StreamedText {
            text: scope.create_rw_signal(text),
            streaming: scope.create_rw_signal(streaming),
        }
    }

    fn push(&self, kind: EntryKind) {
        let id = {
            let mut inner = self.inner.borrow_mut();
            inner.next_entry_id += 1;
            EntryId(inner.next_entry_id)
        };
        self.entries
            .update(|entries| entries.push(Entry { id, kind }));
    }

    fn push_error(&self, message: String) {
        self.close_stream();
        self.push(EntryKind::Error(message));
    }

    fn push_tool_call(&self, call: ToolCall) -> ToolCallEntry {
        self.close_stream();
        let scope = self.thread_scope();
        let entry = ToolCallEntry {
            tool_call_id: call.tool_call_id.clone(),
            call: scope.create_rw_signal(call),
            permission: scope.create_rw_signal(None),
            expanded: scope.create_rw_signal(false),
        };
        self.inner
            .borrow_mut()
            .tool_calls
            .insert(entry.tool_call_id.clone(), entry.clone());
        self.push(EntryKind::ToolCall(entry.clone()));
        entry
    }

    /// Merges `update` into its card, creating the card when the agent
    /// never announced the tool call.
    fn apply_tool_update(&self, update: &ToolCallUpdate) -> ToolCallEntry {
        let existing = self
            .inner
            .borrow()
            .tool_calls
            .get(&update.tool_call_id)
            .cloned();
        match existing {
            Some(entry) => {
                entry.call.update(|call| call.apply(update));
                entry
            }
            None => {
                let mut call = ToolCall {
                    tool_call_id: update.tool_call_id.clone(),
                    ..ToolCall::default()
                };
                call.apply(update);
                self.push_tool_call(call)
            }
        }
    }

    fn append_chunk(
        &self,
        kind: StreamKind,
        message_id: Option<String>,
        content: &ContentBlock,
    ) {
        let text = chunk_text(content);
        let continues = self.inner.borrow().streaming.as_ref().is_some_and(|s| {
            s.kind == kind
                && (s.message_id.is_none()
                    || message_id.is_none()
                    || s.message_id == message_id)
        });
        if !continues {
            self.close_stream();
            let content = self.new_streamed(String::new(), true);
            let collapsed = (kind == StreamKind::Thought)
                .then(|| self.thread_scope().create_rw_signal(false));
            self.push(match (kind, collapsed) {
                (StreamKind::Thought, Some(collapsed)) => {
                    EntryKind::Thought(ThoughtEntry { content, collapsed })
                }
                (StreamKind::User, _) => EntryKind::User(content),
                _ => EntryKind::Assistant(content),
            });
            self.inner.borrow_mut().streaming = Some(Streaming {
                kind,
                message_id: message_id.clone(),
                content,
                collapsed,
                pending: String::new(),
            });
        }
        {
            let mut inner = self.inner.borrow_mut();
            if let Some(streaming) = &mut inner.streaming {
                if streaming.message_id.is_none() {
                    streaming.message_id = message_id;
                }
                streaming.pending.push_str(&text);
            }
        }
        self.schedule_flush();
    }

    fn schedule_flush(&self) {
        let Some(interval) = self.options.coalesce else {
            self.flush();
            return;
        };
        if std::mem::replace(&mut self.inner.borrow_mut().flush_scheduled, true) {
            return;
        }
        let this = self.clone();
        Timer::after(interval, move || {
            this.inner.borrow_mut().flush_scheduled = false;
            this.flush();
        });
    }

    /// Writes streamed text that is still being coalesced to its signal.
    pub fn flush(&self) {
        let pending = {
            let mut inner = self.inner.borrow_mut();
            inner.streaming.as_mut().and_then(|streaming| {
                (!streaming.pending.is_empty()).then(|| {
                    (
                        streaming.content.text,
                        std::mem::take(&mut streaming.pending),
                    )
                })
            })
        };
        if let Some((signal, text)) = pending {
            signal.update(|current| current.push_str(&text));
        }
    }

    /// Completes the entry that receives streamed text, if there is one.
    fn close_stream(&self) {
        self.flush();
        let streaming = self.inner.borrow_mut().streaming.take();
        if let Some(streaming) = streaming {
            streaming.content.streaming.set(false);
            if let Some(collapsed) = streaming.collapsed {
                collapsed.set(true);
            }
        }
    }

    /// Marks every permission request that is still pending as cancelled.
    fn dismiss_permissions(&self) {
        let signals: Vec<_> = {
            let mut inner = self.inner.borrow_mut();
            inner
                .permissions
                .drain()
                .map(|(_, signal)| signal)
                .collect()
        };
        for signal in signals {
            let pending = signal.with_untracked(|request| {
                request
                    .as_ref()
                    .is_some_and(|request| request.state == PermissionState::Pending)
            });
            if pending {
                signal.update(|request| {
                    if let Some(request) = request {
                        request.state = PermissionState::Cancelled;
                    }
                });
            }
        }
    }

    fn end_turn(&self) {
        self.cancelling.set(false);
        self.turn.set(TurnState::Idle);
    }

    /// Drops the transcript and everything that belongs to the session.
    fn reset_thread(&self) {
        self.entries.set(Vec::new());
        {
            let mut inner = self.inner.borrow_mut();
            inner.streaming = None;
            inner.tool_calls.clear();
            inner.permissions.clear();
            inner.turn_plan = None;
            inner.stash.clear();
            if let Some(retired) = inner.retired_scope.take() {
                retired.dispose();
            }
            let fresh = self.scope.create_child();
            inner.retired_scope =
                Some(std::mem::replace(&mut inner.thread_scope, fresh));
        }
        self.session.set(None);
        self.session_title.set(None);
        self.usage.set(None);
        self.commands.set(Vec::new());
        self.modes.set(None);
        self.config_options.set(Vec::new());
        self.end_turn();
    }
}

/// The text a streamed content block contributes to a message.
fn chunk_text(content: &ContentBlock) -> String {
    match content {
        ContentBlock::Text(text) => text.text.clone(),
        ContentBlock::Image(_) => "[image]".to_string(),
        ContentBlock::Audio(_) => "[audio]".to_string(),
        ContentBlock::ResourceLink(link) => {
            let name = link.title.as_deref().unwrap_or(&link.name);
            format!("[{name}]({})", link.uri)
        }
        ContentBlock::Resource(resource) => match &resource.resource.text {
            Some(text) => text.clone(),
            None => format!("[{}]", resource.resource.uri),
        },
        ContentBlock::Unknown(_) => "[unsupported content]".to_string(),
    }
}
