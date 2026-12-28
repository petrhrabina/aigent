//! One conversation: its transcript and what is known about it, as reactive signals.
//!
//! [`ThreadData`] applies what the agent of the thread says and asks. It sends nothing itself,
//! [`AgentPanelData`](crate::AgentPanelData) does.

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use acp::{
    ContentBlock, ContentChunk, PermissionOutcome, PlanEntry, PromptResponse,
    SessionId, SessionUpdate, StopReason, ToolCall, ToolCallId, ToolCallUpdate,
    UsageUpdate,
};
use bridge::{
    RpcError,
    agent::{Options, Permission, Question, ThreadStatus},
};
use floem::reactive::{
    Effect, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith,
};

use crate::{
    changes::{EditState, FileEdit, hunks_of},
    compose::Unsent,
    mention,
    message::{Message, PromptImage},
    question::{QuestionData, QuestionState},
    setup::Chosen,
    tool::started_by,
    transcript::{
        EntryId, EntryKind, EntrySnapshot, Log, PermissionRequest, PermissionState,
        Speaker, ToolCallEntry, UserEntry, add_edits,
    },
    turns::{Row, RowId, ScrollPlace, Shown, Turns, turn_of},
};

/// The error of the bridge for an account without a login.
const NOT_SIGNED_IN: i64 = -32003;

/// The tool by which the agent asks. Its questions have an entry of their own.
const QUESTION_TOOL: &str = "AskUserQuestion";

/// What tells threads apart, also those the bridge does not know yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ThreadKey(pub(crate) u64);

/// How far the thread is with the bridge.
#[derive(Debug, Clone, PartialEq)]
pub enum ThreadPhase {
    /// A new one, which the bridge does not know yet.
    New,
    /// The bridge has it, its history was not read yet.
    Stored,
    /// It is being started, or its history is being read.
    Opening,
    /// It can be talked to.
    Open,
    /// It could not be opened.
    Failed {
        /// What went wrong, for the user.
        message: String,
    },
    /// The bridge that ran it has ended. The next message goes on with it.
    Lost {
        /// What happened, for the user.
        message: String,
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

/// What the next change of the transcript's heights is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resize {
    /// The user opens something. What shows stays, also at the end, which is not followed any
    /// more.
    Open,
    /// The user closes something. When there is nothing more below, the end is followed again.
    Close,
    /// The user was brought to a row, which stays even at the end.
    Reveal,
}

/// The lists over the message, of which one is open at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bar {
    /// What runs in the background.
    Tasks,
    /// The plan of the turn.
    Plan,
}

/// An older message the user writes anew.
#[derive(Debug, Clone)]
pub(crate) struct Editing {
    pub(crate) entry: EntryId,
    /// What the bridge calls it.
    pub(crate) message: String,
    /// The message that was being written before.
    pub(crate) draft: Message,
    /// The agent is going back.
    pub(crate) is_sent: bool,
    /// Why it could not be sent.
    pub(crate) problem: Option<String>,
}

/// What waits for the user.
#[derive(Debug, Clone)]
pub(crate) enum Asked {
    Permission(ToolCallEntry),
    Question(QuestionData),
}

struct ThreadState {
    tool_calls: HashMap<ToolCallId, ToolCallEntry>,
    /// The background tasks, each with the tool call that has started it.
    tasks: HashMap<ToolCallId, (RwSignal<ToolCall>, ToolCallEntry)>,
    /// Sent messages the bridge has not echoed yet, the oldest first.
    not_echoed: Vec<UserEntry>,
    /// The id of the message the bridge echoed last: a message of more blocks is echoed in more
    /// pieces.
    echoed: Option<String>,
    /// The message to send once the thread is open.
    waiting: Option<Vec<ContentBlock>>,
    /// The history was read, or there is none: when it comes again it is dropped.
    has_history: bool,
    /// What comes now is history that is here already.
    skips_history: bool,
}

/// A conversation. Cheap to clone; all clones share the state.
#[derive(Clone)]
pub struct ThreadData {
    pub(crate) key: ThreadKey,
    /// The folder of its project.
    pub(crate) cwd: Rc<Path>,
    /// It was there before this panel.
    pub(crate) is_stored: bool,
    /// What the bridge calls it; `None` until it knows it.
    pub id: RwSignal<Option<SessionId>>,
    /// Its title, once it has one.
    pub title: RwSignal<Option<String>>,
    /// How far it is with the bridge.
    pub phase: RwSignal<ThreadPhase>,
    /// Whether a turn the user started is running.
    pub turn: RwSignal<TurnState>,
    /// What the bridge says it does, which can be work without a turn of the user.
    pub(crate) status: RwSignal<ThreadStatus>,
    /// `true` from a cancel until the turn has ended.
    pub cancelling: RwSignal<bool>,
    pub(crate) log: Log,
    /// Latest context window usage.
    pub usage: RwSignal<Option<UsageUpdate>>,
    /// What it runs with and could, known once its agent was started.
    pub options: RwSignal<Option<Options>>,
    /// Its agent runs and knows what it is told, as far as the panel knows.
    pub(crate) runs: RwSignal<bool>,
    /// The account it runs on; `None` is the default one of the bridge.
    pub(crate) profile: RwSignal<Option<String>>,
    /// What the user chose and the agent does not know yet.
    pub(crate) wanted: RwSignal<Chosen>,
    /// What the user chose since the thread was opened: a new agent has to be told again.
    pub(crate) chosen: RwSignal<Chosen>,
    /// The options are wanted as soon as it is open, which starts its agent.
    pub(crate) wants_options: RwSignal<bool>,
    /// What waits for the user, the oldest first, by what it is answered by.
    pub(crate) asked: RwSignal<Vec<(u64, Asked)>>,
    /// What is written in it and was not sent.
    pub(crate) unsent: Unsent,
    pub(crate) place: RwSignal<ScrollPlace>,
    pub(crate) resize: Rc<Cell<Option<Resize>>>,
    /// The rows the user has opened.
    pub(crate) open_rows: RwSignal<HashSet<RowId>>,
    /// The subagents and background tasks that run, in the order they started.
    pub(crate) tasks: RwSignal<Vec<ToolCallEntry>>,
    /// The plan of the turn.
    pub(crate) plan: RwSignal<Option<RwSignal<Vec<PlanEntry>>>>,
    pub(crate) open_bar: RwSignal<Option<Bar>>,
    pub(crate) editing: RwSignal<Option<Editing>>,
    /// Something the user asked for that was not done, and why.
    pub(crate) notice: RwSignal<Option<String>>,
    scope: Scope,
    state: Rc<RefCell<ThreadState>>,
}

impl std::fmt::Debug for ThreadData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThreadData")
            .field("key", &self.key)
            .field("id", &self.id.get_untracked())
            .field("phase", &self.phase.get_untracked())
            .field("turn", &self.turn.get_untracked())
            .finish_non_exhaustive()
    }
}

impl ThreadData {
    /// A thread of the project at `cwd`: the stored one `id`, or a new one. Its signals live in
    /// `scope`, which is its own.
    pub(crate) fn new(
        scope: Scope,
        key: ThreadKey,
        cwd: PathBuf,
        id: Option<SessionId>,
        coalesce: Option<Duration>,
    ) -> Self {
        let phase = if id.is_some() {
            ThreadPhase::Stored
        } else {
            ThreadPhase::New
        };
        let has_history = id.is_none();
        Self {
            key,
            cwd: cwd.into(),
            is_stored: id.is_some(),
            id: scope.create_rw_signal(id),
            title: scope.create_rw_signal(None),
            phase: scope.create_rw_signal(phase),
            turn: scope.create_rw_signal(TurnState::Idle),
            status: scope.create_rw_signal(ThreadStatus::Idle),
            cancelling: scope.create_rw_signal(false),
            log: Log::new(scope, coalesce),
            usage: scope.create_rw_signal(None),
            options: scope.create_rw_signal(None),
            runs: scope.create_rw_signal(false),
            profile: scope.create_rw_signal(None),
            wanted: scope.create_rw_signal(Chosen::default()),
            chosen: scope.create_rw_signal(Chosen::default()),
            wants_options: scope.create_rw_signal(false),
            asked: scope.create_rw_signal(Vec::new()),
            unsent: Unsent::new(scope),
            place: scope.create_rw_signal(ScrollPlace::End),
            resize: Rc::default(),
            open_rows: scope.create_rw_signal(HashSet::new()),
            tasks: scope.create_rw_signal(Vec::new()),
            plan: scope.create_rw_signal(None),
            open_bar: scope.create_rw_signal(None),
            editing: scope.create_rw_signal(None),
            notice: scope.create_rw_signal(None),
            scope,
            state: Rc::new(RefCell::new(ThreadState {
                tool_calls: HashMap::new(),
                tasks: HashMap::new(),
                not_echoed: Vec::new(),
                echoed: None,
                waiting: None,
                has_history,
                skips_history: false,
            })),
        }
    }

    pub(crate) fn scope(&self) -> Scope {
        self.scope
    }

    pub(crate) fn is(&self, id: &SessionId) -> bool {
        self.id.with_untracked(|own| own.as_ref() == Some(id))
    }

    /// A new one in which nothing was said.
    pub(crate) fn is_blank(&self) -> bool {
        !self.is_stored
            && self.turn.get_untracked() == TurnState::Idle
            && self.log.entries.with_untracked(Vec::is_empty)
    }

    /// Whether its agent does something. Reactive.
    pub(crate) fn is_working(&self) -> bool {
        self.turn.get() == TurnState::Running
            || matches!(
                self.status.get(),
                ThreadStatus::Working | ThreadStatus::Waiting
            )
    }

    /// Whether something waits for the user. Reactive.
    pub(crate) fn is_waiting(&self) -> bool {
        !self.asked.with(Vec::is_empty)
    }

    /// What waits for the user the longest. Reactive.
    pub(crate) fn first_asked(&self) -> Option<(u64, Asked)> {
        self.asked.with(|asked| asked.first().cloned())
    }

    /// The file a message names by `path`: in the folder of the project, or beside a file a tool
    /// has worked on, the last one first. A document the agent has read names its files so.
    pub fn file_named(&self, path: &Path) -> Option<PathBuf> {
        let folders = self.log.entries.with_untracked(|entries| {
            let tools = entries.iter().rev().filter_map(|entry| match &entry.kind {
                EntryKind::ToolCall(tool) => Some(tool),
                _ => None,
            });
            let folders = tools.flat_map(|tool| {
                tool.call.with_untracked(|call| {
                    let files =
                        call.locations.iter().map(|at| self.cwd.join(&at.path));
                    files
                        .filter_map(|file| Some(file.parent()?.to_path_buf()))
                        .collect::<Vec<_>>()
                })
            });
            folders.collect::<Vec<_>>()
        });
        let mut folders = std::iter::once(self.cwd.to_path_buf()).chain(folders);
        folders
            .find_map(|folder| Some(folder.join(path)).filter(|file| file.is_file()))
    }

    /// A plain copy of the transcript. Text that is still being coalesced is included.
    pub fn snapshot(&self) -> Vec<EntrySnapshot> {
        self.log.snapshot()
    }

    // -- the way to the bridge -----------------------------------------------

    /// The bridge is being asked for the thread. A history that comes is read the first time
    /// and dropped later: after an end of the bridge the transcript here is as good.
    pub(crate) fn opening(&self) {
        self.phase.set(ThreadPhase::Opening);
        let mut state = self.state.borrow_mut();
        state.skips_history = state.has_history;
        if !state.has_history {
            drop(state);
            self.log.begin_history();
        }
    }

    /// The bridge has answered. Returns the message that waited for that.
    pub(crate) fn opened(
        &self,
        result: Result<Option<Options>, RpcError>,
    ) -> Option<Vec<ContentBlock>> {
        let waiting = {
            let mut state = self.state.borrow_mut();
            state.skips_history = false;
            state.has_history |= result.is_ok();
            state.waiting.take()
        };
        self.forget_plan();
        self.log.end_history(result.is_ok());
        match result {
            Ok(_) => {
                self.phase.set(ThreadPhase::Open);
                waiting
            }
            Err(err) => {
                if waiting.is_some() {
                    self.log.push(EntryKind::Error(format!(
                        "The message could not be sent: {}",
                        err.message
                    )));
                }
                self.end_turn();
                self.unsent.held.set(true);
                let message = reason(&err);
                tracing::warn!(target: "aigent::shown", title = "Agent", "{message}");
                self.phase.set(ThreadPhase::Failed { message });
                None
            }
        }
    }

    /// The bridge has ended with the agent of the thread.
    pub(crate) fn lost(&self, message: &str) {
        self.close_streams();
        self.withdraw_all();
        self.end_turn();
        self.unsent.held.set(true);
        self.tasks.set(Vec::new());
        if self.phase.get_untracked() == ThreadPhase::Open {
            self.status.set(ThreadStatus::Failed);
            self.runs.set(false);
            self.wants_again();
            self.phase.set(ThreadPhase::Lost {
                message: message.to_string(),
            });
        }
    }

    /// The bridge does not have it open any more: the next message opens it again.
    pub(crate) fn reopens(&self) {
        self.wants_again();
        self.runs.set(false);
        self.options.set(None);
        self.phase.set(ThreadPhase::Stored);
    }

    /// It goes on with another agent, which does not run yet.
    pub(crate) fn agent_is_new(&self) {
        self.wants_again();
        self.runs.set(false);
    }

    /// The next agent has to be told what the user chose for this one.
    fn wants_again(&self) {
        let again = self.options.with_untracked(|options| {
            let options = options.as_ref()?;
            Some(self.chosen.with_untracked(|chosen| chosen.as_in(options)))
        });
        let Some(mut again) = again else {
            return;
        };
        self.wanted.update(|wanted| {
            if wanted.model.is_some() {
                again.effort = None;
            }
            *wanted = Chosen {
                mode: wanted.mode.take().or(again.mode),
                model: wanted.model.take().or(again.model),
                effort: wanted.effort.take().or(again.effort),
            };
        });
    }

    /// Tells in the transcript that something the user wanted was not done.
    pub(crate) fn failed(&self, message: String) {
        tracing::warn!(target: "aigent::shown", title = "Agent", "{message}");
        self.log.push(EntryKind::Error(message));
    }

    // -- turns ---------------------------------------------------------------

    /// Shows the message `content`, which is being sent.
    pub(crate) fn sent(&self, content: &[ContentBlock], images: Vec<PromptImage>) {
        self.close_streams();
        let text = content.iter().filter_map(|block| match block {
            ContentBlock::ResourceLink(file) => mention::linked(file),
            block => block.as_text().map(str::to_string),
        });
        let user = self.log.push_sent(text.collect(), images);
        self.state.borrow_mut().not_echoed.push(user);
        self.forget_plan();
        self.notice.set(None);
        self.cancelling.set(false);
        self.turn.set(TurnState::Running);
        self.place.set(ScrollPlace::End);
    }

    /// Keeps `content` until the thread is open.
    pub(crate) fn wait_for_open(&self, content: Vec<ContentBlock>) {
        self.state.borrow_mut().waiting = Some(content);
    }

    pub(crate) fn turn_ended(&self, result: Result<PromptResponse, RpcError>) {
        self.close_streams();
        self.withdraw_all();
        match result {
            Ok(response) => {
                if response.stop_reason != StopReason::EndTurn {
                    self.log.push(EntryKind::TurnEnd(response.stop_reason));
                }
            }
            Err(err) if err.is_connection_closed() => {
                self.log.push(EntryKind::Error(
                    "The agent stopped before the turn was finished.".to_string(),
                ));
            }
            Err(err) => self.log.push(EntryKind::Error(reason(&err))),
        }
        self.end_turn();
    }

    /// The turn that runs was asked to stop. What it asked is not needed any more.
    pub(crate) fn cancel_asked(&self) {
        self.withdraw_all();
        self.cancelling.set(true);
    }

    fn end_turn(&self) {
        self.state.borrow_mut().not_echoed.clear();
        self.cancelling.set(false);
        self.turn.set(TurnState::Idle);
        // A subagent the turn waited for has ended with it.
        self.tasks.update(|tasks| {
            tasks.retain(|task| Effect::untrack(|| task.runs_in_background()))
        });
    }

    fn forget_plan(&self) {
        if self.plan.with_untracked(Option::is_some) {
            self.plan.set(None);
        }
    }

    /// The message that is edited was not sent because of `problem`.
    pub(crate) fn edit_failed(&self, problem: &str) {
        self.editing.update(|editing| {
            if let Some(editing) = editing {
                editing.is_sent = false;
                editing.problem = Some(problem.to_string());
            }
        });
    }

    /// The agent has gone back to before the entry `from`: it and what came after are gone, and
    /// what ran has ended.
    pub(crate) fn forget_from(&self, from: EntryId) {
        self.close_streams();
        let removed = self.log.truncate(from);
        let is_gone = |id: &ToolCallId| {
            removed.iter().any(|entry| {
                matches!(&entry.kind, EntryKind::ToolCall(tool)
                    if tool.tool_call_id == *id)
            })
        };
        {
            let mut state = self.state.borrow_mut();
            state.tool_calls.retain(|id, _| !is_gone(id));
            state.tasks.clear();
        }
        self.tasks.set(Vec::new());
        self.forget_plan();
    }

    /// All the agent has said in the turn that starts with the entry `turn`, as Markdown.
    pub(crate) fn answer_of(&self, turn: EntryId) -> String {
        self.log.entries.with_untracked(|entries| {
            let turn = turn_of(entries, turn).unwrap_or_default();
            let texts = entries[turn].iter().filter_map(|entry| match entry.kind {
                EntryKind::Assistant(content) => Some(content.text.get_untracked()),
                _ => None,
            });
            texts.collect::<Vec<_>>().join("\n\n")
        })
    }

    // -- what the agent does -------------------------------------------------

    pub(crate) fn status_changed(
        &self,
        status: ThreadStatus,
        title: Option<String>,
    ) {
        if matches!(status, ThreadStatus::Idle | ThreadStatus::Failed) {
            self.close_streams();
        }
        self.status.set(status);
        if title.is_some() {
            self.title.set(title);
        }
    }

    /// Applies what the agent did; `parent` is the tool call of the subagent that did it.
    pub(crate) fn update(&self, update: SessionUpdate, parent: Option<&ToolCallId>) {
        if let SessionUpdate::UsageUpdate(usage) = update {
            self.usage.set(Some(usage));
            return;
        }
        if self.state.borrow().skips_history {
            return;
        }
        let log = self.log_of(parent);
        match update {
            SessionUpdate::UserMessageChunk(chunk) => self.user_chunk(&log, chunk),
            SessionUpdate::AgentMessageChunk(chunk) => {
                log.append(Speaker::Assistant, chunk.message_id, &chunk.content)
            }
            SessionUpdate::AgentThoughtChunk(chunk) => {
                log.append(Speaker::Thought, chunk.message_id, &chunk.content)
            }
            SessionUpdate::ToolCall(call) => {
                if self.task_told(&call) {
                    return;
                }
                match self.tool_call(&call.tool_call_id) {
                    Some(entry) => {
                        entry.call.set(call);
                        self.note_task(&entry);
                    }
                    None => {
                        self.push_tool_call(&log, call, parent);
                    }
                }
            }
            SessionUpdate::ToolCallUpdate(update) => {
                let task =
                    self.state.borrow().tasks.get(&update.tool_call_id).cloned();
                match task {
                    Some((task, of)) => {
                        task.update(|task| task.apply(&update));
                        self.note_task(&of);
                    }
                    None => {
                        self.apply_tool_update(&log, &update, parent);
                    }
                }
            }
            SessionUpdate::Plan(plan) => {
                let known = match parent {
                    None => self.plan.get_untracked(),
                    Some(_) => log.plan(),
                };
                match known {
                    Some(signal) => signal.set(plan.entries),
                    None => {
                        let signal = self.scope.create_rw_signal(plan.entries);
                        log.push(EntryKind::Plan(signal));
                        if parent.is_none() {
                            self.plan.set(Some(signal));
                        }
                    }
                }
            }
            SessionUpdate::SessionInfoUpdate(info) => {
                if info.title.is_some() {
                    self.title.set(info.title);
                }
            }
            // The bridge tells them as the options of the thread.
            SessionUpdate::AvailableCommandsUpdate(_)
            | SessionUpdate::CurrentModeUpdate(_)
            | SessionUpdate::ConfigOptionUpdate(_)
            | SessionUpdate::UsageUpdate(_) => {}
            SessionUpdate::Unknown(value) => {
                tracing::debug!(
                    "agent_ui: ignoring unknown update {:?}",
                    value.get(SessionUpdate::TAG)
                );
            }
        }
    }

    /// The log of the subagent the tool call `parent` runs, or the thread's own.
    fn log_of(&self, parent: Option<&ToolCallId>) -> Log {
        let Some(tool) = parent.and_then(|parent| self.tool_call(parent)) else {
            return self.log.clone();
        };
        if let Some(log) = tool.children.get_untracked() {
            return log;
        }
        let log = self.log.child();
        tool.children.set(Some(log.clone()));
        log
    }

    fn user_chunk(&self, log: &Log, chunk: ContentChunk) {
        let id = chunk.message_id.or_else(|| {
            let id = chunk.meta.as_ref()?.get("messageId")?;
            Some(id.as_str()?.to_string())
        });
        if id.is_some() && self.state.borrow().echoed == id {
            return;
        }
        let sent = {
            let mut state = self.state.borrow_mut();
            // The history is of messages sent before.
            let is_echo = !state.not_echoed.is_empty()
                && self.phase.get_untracked() == ThreadPhase::Open;
            is_echo.then(|| {
                state.echoed = id.clone();
                state.not_echoed.remove(0)
            })
        };
        match sent {
            Some(sent) => sent.message_id.set(id),
            None => {
                self.forget_plan();
                let mut content = chunk.content;
                if let ContentBlock::Text(text) = &mut content
                    && let Cow::Owned(linked) =
                        mention::from_history(&text.text, &self.cwd)
                {
                    text.text = linked;
                }
                log.append(Speaker::User, id, &content);
            }
        }
    }

    fn tool_call(&self, id: &ToolCallId) -> Option<ToolCallEntry> {
        self.state.borrow().tool_calls.get(id).cloned()
    }

    fn push_tool_call(
        &self,
        log: &Log,
        call: ToolCall,
        parent: Option<&ToolCallId>,
    ) -> ToolCallEntry {
        let entry = ToolCallEntry::new(self.scope, call, parent.cloned());
        self.state
            .borrow_mut()
            .tool_calls
            .insert(entry.tool_call_id.clone(), entry.clone());
        log.push(EntryKind::ToolCall(entry.clone()));
        self.note_task(&entry);
        entry
    }

    /// Takes `call` as the background task of the tool call that has started it, which has a
    /// row already. Returns whether it is one.
    fn task_told(&self, call: &ToolCall) -> bool {
        let of = started_by(call).map(ToolCallId::from);
        let Some(of) = of.and_then(|of| self.tool_call(&of)) else {
            return false;
        };
        let task = self.scope.create_rw_signal(call.clone());
        self.state
            .borrow_mut()
            .tasks
            .insert(call.tool_call_id.clone(), (task, of.clone()));
        of.task.set(Some(task));
        self.note_task(&of);
        true
    }

    /// Keeps the list of what runs up to date with `entry`.
    fn note_task(&self, entry: &ToolCallEntry) {
        let runs = Effect::untrack(|| entry.is_task());
        let is_it = |of: &ToolCallEntry| of.tool_call_id == entry.tool_call_id;
        let is_listed = self.tasks.with_untracked(|tasks| tasks.iter().any(is_it));
        match (runs, is_listed) {
            (true, false) => self.tasks.update(|tasks| tasks.push(entry.clone())),
            (false, true) => {
                self.tasks.update(|tasks| tasks.retain(|of| !is_it(of)))
            }
            _ => {}
        }
    }

    /// Merges `update` into its card, creating the card when the agent
    /// never announced the tool call.
    fn apply_tool_update(
        &self,
        log: &Log,
        update: &ToolCallUpdate,
        parent: Option<&ToolCallId>,
    ) -> ToolCallEntry {
        if let Some(entry) = self.tool_call(&update.tool_call_id) {
            entry.call.update(|call| call.apply(update));
            self.note_task(&entry);
            return entry;
        }
        let mut call = ToolCall {
            tool_call_id: update.tool_call_id.clone(),
            ..ToolCall::default()
        };
        call.apply(update);
        self.push_tool_call(log, call, parent)
    }

    // -- what the agent asks -------------------------------------------------

    pub(crate) fn permission_asked(&self, id: u64, permission: Permission) {
        let Permission {
            tool_call,
            options,
            parent,
            ..
        } = permission;
        let log = self.log_of(parent.as_ref());
        let entry = self.apply_tool_update(&log, &tool_call, parent.as_ref());
        entry.permission.set(Some(PermissionRequest {
            id,
            options,
            state: PermissionState::Pending,
        }));
        if parent.is_some() {
            self.log.push(EntryKind::Asking(entry.clone()));
        }
        self.asked
            .update(|asked| asked.push((id, Asked::Permission(entry))));
    }

    pub(crate) fn question_asked(&self, id: u64, question: Question) {
        let is_its_tool = |kind: &EntryKind| match kind {
            EntryKind::ToolCall(tool) => tool.call.with_untracked(|call| {
                let name = call.meta.as_ref().and_then(|meta| meta.get("toolName"));
                name.is_some_and(|name| name == QUESTION_TOOL)
                    && !matches!(
                        call.status,
                        acp::ToolCallStatus::Completed | acp::ToolCallStatus::Failed
                    )
            }),
            _ => false,
        };
        // Its tool call would say the same once more.
        self.log_of(question.parent.as_ref())
            .retain(|kind| !is_its_tool(kind));
        let data = QuestionData::new(self.scope, id, question.questions);
        self.log.push(EntryKind::Question(data.clone()));
        self.asked
            .update(|asked| asked.push((id, Asked::Question(data))));
    }

    /// What waits under `id`, which does not wait any more.
    fn take_asked(&self, id: u64) -> Option<Asked> {
        let at = self
            .asked
            .with_untracked(|asked| asked.iter().position(|(of, _)| *of == id))?;
        self.asked.try_update(|asked| asked.remove(at).1)
    }

    fn set_permission(&self, tool: &ToolCallEntry, state: PermissionState) {
        tool.permission.update(|permission| {
            if let Some(permission) = permission {
                permission.state = state;
            }
        });
        self.log.retain(|kind| {
            !matches!(kind, EntryKind::Asking(asking)
                if asking.tool_call_id == tool.tool_call_id)
        });
    }

    /// The user has picked an option for the permission `id`. `None` when it does not wait or
    /// has no such option.
    pub(crate) fn decide(
        &self,
        id: u64,
        option: &acp::PermissionOptionId,
    ) -> Option<PermissionOutcome> {
        let known = self.asked.with_untracked(|asked| {
            asked.iter().any(|(of, asked)| match asked {
                Asked::Permission(tool) if *of == id => {
                    tool.permission.with_untracked(|permission| {
                        permission.iter().any(|permission| {
                            let mut options = permission.options.iter();
                            options.any(|of| of.option_id == *option)
                        })
                    })
                }
                _ => false,
            })
        });
        if !known {
            tracing::debug!("agent_ui: permission {id} has no option {option}");
            return None;
        }
        if let Some(Asked::Permission(tool)) = self.take_asked(id) {
            let state = PermissionState::Selected(option.clone());
            self.set_permission(&tool, state);
        }
        Some(PermissionOutcome::selected(option.clone()))
    }

    /// The user has answered the questions.
    pub(crate) fn answered(&self, question: &QuestionData) {
        self.take_asked(question.id);
        question
            .state
            .set(QuestionState::Answered(question.answers()));
    }

    /// Nobody needs the answer to `id` any more. Returns whether it waited here.
    pub(crate) fn withdraw(&self, id: u64) -> bool {
        let Some(asked) = self.take_asked(id) else {
            return false;
        };
        match asked {
            Asked::Permission(tool) => {
                self.set_permission(&tool, PermissionState::Cancelled)
            }
            Asked::Question(question) => {
                question.state.set(QuestionState::Cancelled)
            }
        }
        true
    }

    fn withdraw_all(&self) {
        let ids: Vec<u64> = self
            .asked
            .with_untracked(|asked| asked.iter().map(|(id, _)| *id).collect());
        for id in ids {
            self.withdraw(id);
        }
    }

    // -- what has changed ----------------------------------------------------

    /// The change `edit` of `tool` with what the agent has changed in the file since.
    pub(crate) fn with_later(
        &self,
        tool: &ToolCallEntry,
        edit: FileEdit,
    ) -> FileEdit {
        let mut edits = Vec::new();
        self.log
            .entries
            .with_untracked(|entries| add_edits(entries, &mut edits));
        let last = edits.iter().rposition(|(id, _)| *id == tool.tool_call_id);
        let later = last.map_or(0, |last| last + 1);
        let later =
            hunks_of(edits[later..].iter().map(|(_, edit)| edit), &edit.path);
        FileEdit { later, ..edit }
    }

    /// The files the turn that starts with the entry `turn` has changed, in the order it came to
    /// them.
    pub(crate) fn changes_of(&self, turn: EntryId) -> Vec<FileEdit> {
        let (mut edits, mut later) = (Vec::new(), Vec::new());
        self.log.entries.with_untracked(|entries| {
            if let Some(turn) = turn_of(entries, turn) {
                add_edits(&entries[turn.clone()], &mut edits);
                add_edits(&entries[turn.end..], &mut later);
            }
        });
        let mut files: Vec<FileEdit> = Vec::new();
        for (_, edit) in &edits {
            let is_new = files.iter().all(|file| file.path != edit.path);
            if edit.state == EditState::Done && is_new {
                let of = |edits: &[(ToolCallId, FileEdit)]| {
                    hunks_of(edits.iter().map(|(_, edit)| edit), &edit.path)
                };
                files.push(FileEdit {
                    path: edit.path.clone(),
                    hunks: of(&edits),
                    later: of(&later),
                    state: EditState::Done,
                });
            }
        }
        files
    }

    // -- what is shown -------------------------------------------------------

    /// The transcript is about to grow or shrink because the user has opened or closed something.
    pub(crate) fn resizes(&self, opens: bool) {
        let what = if opens { Resize::Open } else { Resize::Close };
        self.resize.set(Some(what));
    }

    /// Opens what the row `id` has closed, or closes it. What shows stays where it is.
    pub(crate) fn toggle_row(&self, id: RowId) {
        let is_open = self.open_rows.with_untracked(|open| open.contains(&id));
        self.resizes(!is_open);
        if !is_open {
            self.open_rows.update(|open| {
                open.insert(id);
            });
            return;
        }
        let is_inside = match id {
            RowId::Steps(turn) => self.is_in_steps(turn),
            _ => false,
        };
        Effect::batch(|| {
            if is_inside {
                self.place.set(ScrollPlace::At(id, 0.0));
            }
            self.open_rows.update(|open| {
                open.remove(&id);
            });
        });
    }

    /// Whether a step of the turn that starts with `turn` is at the top of what shows.
    fn is_in_steps(&self, turn: EntryId) -> bool {
        let place = self.place.get_untracked();
        let ScrollPlace::At(RowId::Entry(id) | RowId::Group(id), _) = place else {
            return false;
        };
        self.log.entries.with_untracked(|entries| {
            let at = entries.iter().rposition(|entry| entry.id == id);
            let steps = turn_of(entries, turn);
            at.zip(steps)
                .is_some_and(|(at, turn)| turn.start < at && at + 1 < turn.end)
        })
    }

    /// Opens or closes the steps of the turn the user looks at. Returns whether there is one.
    pub(crate) fn toggle_steps(&self) -> bool {
        let is_working = Effect::untrack(|| self.is_working());
        let turn = self.log.entries.with_untracked(|entries| {
            self.open_rows.with_untracked(|open| {
                let how = Shown {
                    open,
                    is_working,
                    is_nested: false,
                };
                let rows = Turns::default().rows(entries, &how);
                let looks_at = match self.place.get_untracked() {
                    ScrollPlace::End => None,
                    ScrollPlace::At(id, _) => {
                        rows.iter().position(|row| row.id == id)
                    }
                };
                let is_steps =
                    |row: &Row| matches!(row.id, RowId::Steps(_)).then_some(row.id);
                let Some(at) = looks_at else {
                    return rows.iter().rev().find_map(is_steps);
                };
                // The user may look at the message the steps come after, or at the steps.
                let is_message =
                    matches!(entries[rows[at].of.start].kind, EntryKind::User(_));
                let up_to = if is_message { at + 1 } else { at };
                let up_to = up_to.min(rows.len() - 1);
                let before = rows[..=up_to].iter().rev().find_map(is_steps);
                before.or_else(|| rows[up_to..].iter().find_map(is_steps))
            })
        });
        if let Some(turn) = turn {
            self.toggle_row(turn);
        }
        turn.is_some()
    }

    /// Shows the row of `tool`, or of the tool call whose subagent made it, and its content.
    pub(crate) fn reveal(&self, tool: &ToolCallEntry) {
        let mut shown = tool.clone();
        shown.expanded.set(Some(true));
        while let Some(parent) =
            shown.parent.as_ref().and_then(|id| self.tool_call(id))
        {
            shown = parent;
            shown.expanded.set(Some(true));
        }
        let found = self.log.entries.with_untracked(|entries| {
            let at = entries.iter().rposition(|entry| {
                matches!(&entry.kind, EntryKind::ToolCall(of)
                    if of.tool_call_id == shown.tool_call_id)
            })?;
            let turn = turn_of(entries, entries[at].id)?;
            Some((entries[at].id, entries[turn.start].id))
        });
        let Some((id, turn)) = found else {
            return;
        };
        self.resize.set(Some(Resize::Reveal));
        Effect::batch(|| {
            self.open_rows.update(|open| {
                open.insert(RowId::Steps(turn));
            });
            self.place.set(ScrollPlace::At(RowId::Entry(id), 0.0));
        });
    }

    fn close_streams(&self) {
        self.log.close_stream();
        let children: Vec<Log> = self
            .state
            .borrow()
            .tool_calls
            .values()
            .filter_map(|tool| tool.children.get_untracked())
            .collect();
        for log in children {
            log.close_stream();
        }
    }
}

/// What the user is told about an error of the bridge.
fn reason(err: &RpcError) -> String {
    if err.code == NOT_SIGNED_IN {
        return format!(
            "The agent is not signed in: {}. Sign in with its own command line tool \
             and try again.",
            err.message.trim_end_matches('.')
        );
    }
    err.message.clone()
}
