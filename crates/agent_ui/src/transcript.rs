//! A transcript: its entries, and the [`Log`] that grows them from what the agent says.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use acp::{
    ContentBlock, PermissionOption, PermissionOptionId, PlanEntry, StopReason,
    ToolCall, ToolCallId,
};
use floem::{
    prelude::Timer,
    reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
};

use crate::{
    changes::{FileEdit, edits_of},
    mention,
    message::PromptImage,
    question::{QuestionData, QuestionState},
    tool::{ToolClass, class_of, is_background, is_running, is_short_edit},
};

/// Stable identifier of an entry, unique within a thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryId(pub(crate) u64);

/// Text that grows while the agent streams it.
#[derive(Debug, Clone, Copy)]
pub struct StreamedText {
    /// The text received so far (Markdown for agent messages).
    pub text: RwSignal<String>,
    /// `true` until the message is complete.
    pub streaming: RwSignal<bool>,
}

/// A message of the user.
#[derive(Debug, Clone, Copy)]
pub struct UserEntry {
    /// What was sent.
    pub content: StreamedText,
    /// The images that were sent with it.
    pub(crate) images: RwSignal<Vec<PromptImage>>,
    /// What the bridge calls the message, known once it has got it.
    pub message_id: RwSignal<Option<String>>,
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
    /// Nobody needs the decision any more.
    Cancelled,
}

/// A permission request shown on its tool call card.
#[derive(Debug, Clone, PartialEq)]
pub struct PermissionRequest {
    /// What it is answered by.
    pub id: u64,
    /// The choices offered by the agent.
    pub options: Vec<PermissionOption>,
    /// Whether and how it was answered.
    pub state: PermissionState,
}

impl PermissionRequest {
    /// Whether it waits for the user.
    pub(crate) fn is_pending(&self) -> bool {
        self.state == PermissionState::Pending
    }

    /// The option the user picked, if any.
    pub(crate) fn selected_option(&self) -> Option<&PermissionOption> {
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
    /// Identifier of the tool call within the thread.
    pub tool_call_id: ToolCallId,
    /// The tool call with every update merged in.
    pub call: RwSignal<ToolCall>,
    /// The permission request bound to this tool call, if there was one.
    pub permission: RwSignal<Option<PermissionRequest>>,
    /// Whether the user opened or closed its content. View state, kept here so it
    /// survives a rebuild of the view. `None` leaves it to what the call is.
    pub(crate) expanded: RwSignal<Option<bool>>,
    /// What the subagent this call runs said and did.
    pub(crate) children: RwSignal<Option<Log>>,
    /// The tool call of the subagent that made this one.
    pub(crate) parent: Option<ToolCallId>,
    /// The background task this call has started, which goes on after it.
    pub(crate) task: RwSignal<Option<RwSignal<ToolCall>>>,
    /// When it came here.
    pub(crate) since: Instant,
}

impl ToolCallEntry {
    /// One that was just told, by the subagent of `parent` or by the agent itself.
    pub(crate) fn new(
        scope: Scope,
        call: ToolCall,
        parent: Option<ToolCallId>,
    ) -> Self {
        Self {
            tool_call_id: call.tool_call_id.clone(),
            call: scope.create_rw_signal(call),
            permission: scope.create_rw_signal(None),
            expanded: scope.create_rw_signal(None),
            children: scope.create_rw_signal(None),
            parent,
            task: scope.create_rw_signal(None),
            since: Instant::now(),
        }
    }

    /// Whether its task runs in the background. Reactive.
    pub(crate) fn runs_in_background(&self) -> bool {
        match self.task.get() {
            Some(task) => task.with(is_running),
            None => self
                .call
                .with(|call| is_background(call) && is_running(call)),
        }
    }

    /// Whether it does something, or what it started does. Reactive.
    pub(crate) fn is_running(&self) -> bool {
        self.call.with(is_running) || self.runs_in_background()
    }

    /// Whether it can be stopped alone, as a subagent and a background task can. Reactive.
    pub(crate) fn is_task(&self) -> bool {
        self.runs_in_background()
            || self
                .call
                .with(|call| class_of(call) == ToolClass::Agent && is_running(call))
    }

    /// What the bridge stops it by.
    pub(crate) fn task_id(&self) -> ToolCallId {
        let task = self.task.get_untracked();
        task.map_or_else(
            || self.tool_call_id.clone(),
            |task| task.with_untracked(|task| task.tool_call_id.clone()),
        )
    }

    /// What it has changed and then what its subagent has, by tool call and file.
    pub(crate) fn add_edits(&self, edits: &mut Vec<(ToolCallId, FileEdit)>) {
        let own = self.call.with_untracked(edits_of);
        let own = own.into_iter();
        edits.extend(own.map(|edit| (self.tool_call_id.clone(), edit)));
        self.children.with_untracked(|children| {
            if let Some(log) = children {
                log.entries
                    .with_untracked(|entries| add_edits(entries, edits));
            }
        });
    }

    /// Whether it waits for the user. Reactive.
    pub(crate) fn is_asking(&self) -> bool {
        self.permission.with(|permission| {
            permission
                .as_ref()
                .is_some_and(PermissionRequest::is_pending)
        })
    }

    /// Whether its content shows: as the user left it, or when it is to be read. Reactive.
    pub(crate) fn is_open(&self) -> bool {
        let as_it_is = || self.call.with(is_short_edit);
        self.is_asking() || self.expanded.get().unwrap_or_else(as_it_is)
    }
}

/// Adds what the tool calls among `entries` have changed, in their order.
pub(crate) fn add_edits(entries: &[Entry], edits: &mut Vec<(ToolCallId, FileEdit)>) {
    for entry in entries {
        if let EntryKind::ToolCall(tool) = &entry.kind {
            tool.add_edits(edits);
        }
    }
}

/// What a transcript entry is.
#[derive(Debug, Clone)]
pub enum EntryKind {
    /// A message of the user.
    User(UserEntry),
    /// A message of the agent.
    Assistant(StreamedText),
    /// Reasoning of the agent.
    Thought(ThoughtEntry),
    /// A tool call.
    ToolCall(ToolCallEntry),
    /// A tool call of a subagent that needs the user. The subagent's own entries are in its
    /// card, which may be closed, so it is shown here until it is decided.
    Asking(ToolCallEntry),
    /// Questions of the agent.
    Question(QuestionData),
    /// The agent's plan; replaced as a whole by later plan updates of the
    /// same turn.
    Plan(RwSignal<Vec<PlanEntry>>),
    /// The turn ended for a reason other than `end_turn`.
    TurnEnd(StopReason),
    /// Something failed.
    Error(String),
}

/// One row of a transcript.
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
        /// The entries of its subagent.
        children: Vec<EntrySnapshot>,
    },
    /// The permission request of a subagent's tool call.
    Asking(PermissionRequest),
    /// Questions, with the answers when they were given.
    Question {
        /// The texts of the questions.
        questions: Vec<String>,
        /// By the texts of the questions; `None` while they wait or when nobody answered.
        answers: Option<Vec<(String, String)>>,
        /// They wait for the user.
        pending: bool,
    },
    /// The plan.
    Plan(Vec<PlanEntry>),
    /// The turn ended for a reason other than `end_turn`.
    TurnEnd(StopReason),
    /// Something failed.
    Error(String),
}

impl Entry {
    pub(crate) fn snapshot(&self) -> EntrySnapshot {
        match &self.kind {
            EntryKind::User(user) => {
                EntrySnapshot::User(user.content.text.get_untracked())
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
                children: tool.children.with_untracked(|children| {
                    children.as_ref().map(Log::snapshot).unwrap_or_default()
                }),
            },
            EntryKind::Asking(tool) => match tool.permission.get_untracked() {
                Some(permission) => EntrySnapshot::Asking(permission),
                None => EntrySnapshot::Error("nothing is asked".to_string()),
            },
            EntryKind::Question(question) => {
                let state = question.state.get_untracked();
                EntrySnapshot::Question {
                    questions: question
                        .items
                        .iter()
                        .map(|item| item.question.clone())
                        .collect(),
                    pending: state == QuestionState::Pending,
                    answers: match state {
                        QuestionState::Answered(answers) => {
                            Some(answers.into_iter().collect())
                        }
                        QuestionState::Pending | QuestionState::Cancelled => None,
                    },
                }
            }
            EntryKind::Plan(plan) => EntrySnapshot::Plan(plan.get_untracked()),
            EntryKind::TurnEnd(reason) => EntrySnapshot::TurnEnd(reason.clone()),
            EntryKind::Error(message) => EntrySnapshot::Error(message.clone()),
        }
    }
}

/// Who streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Speaker {
    User,
    Assistant,
    Thought,
}

/// The entry that currently receives streamed text.
struct Streaming {
    speaker: Speaker,
    message_id: Option<String>,
    content: StreamedText,
    collapsed: Option<RwSignal<bool>>,
    /// Those of a message of the user.
    images: RwSignal<Vec<PromptImage>>,
    /// Text that has arrived but is not in the signal yet.
    pending: String,
}

#[derive(Default)]
struct LogState {
    streaming: Option<Streaming>,
    flush_scheduled: bool,
    /// The history that is being read, while it is.
    history: Option<Vec<Entry>>,
}

/// The entries of a thread, or of a subagent in one. Cheap to clone; all clones are the same.
#[derive(Clone)]
pub(crate) struct Log {
    /// The oldest first.
    pub(crate) entries: RwSignal<Vec<Entry>>,
    scope: Scope,
    /// The last id given in the thread.
    ids: Rc<Cell<u64>>,
    coalesce: Option<Duration>,
    state: Rc<RefCell<LogState>>,
}

impl std::fmt::Debug for Log {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let len = self.entries.with_untracked(Vec::len);
        f.debug_struct("Log").field("entries", &len).finish()
    }
}

impl Log {
    /// An empty one whose signals live in `scope`. Streamed text is written to its signal once
    /// per `coalesce`, or at once.
    pub(crate) fn new(scope: Scope, coalesce: Option<Duration>) -> Self {
        Self {
            entries: scope.create_rw_signal(Vec::new()),
            scope,
            ids: Rc::default(),
            coalesce,
            state: Rc::default(),
        }
    }

    /// An empty one of the same thread.
    pub(crate) fn child(&self) -> Self {
        Self {
            entries: self.scope.create_rw_signal(Vec::new()),
            state: Rc::default(),
            ..self.clone()
        }
    }

    /// Takes what comes until [`Log::end_history`] as what was before the entries there are.
    /// It is shown when it is complete: thousands of entries that come one by one would be as
    /// many updates of the view.
    pub(crate) fn begin_history(&self) {
        self.close_stream();
        self.state.borrow_mut().history = Some(Vec::new());
    }

    /// The history is complete, or could not be read to its end, and then none of it is kept:
    /// it comes again from the start.
    pub(crate) fn end_history(&self, complete: bool) {
        self.close_stream();
        let history = self.state.borrow_mut().history.take();
        if let Some(history) = history
            && complete
            && !history.is_empty()
        {
            self.entries.update(|entries| {
                entries.splice(0..0, history);
            });
        }
    }

    fn entry(&self, kind: EntryKind) -> Entry {
        self.ids.set(self.ids.get() + 1);
        Entry {
            id: EntryId(self.ids.get()),
            kind,
        }
    }

    /// Adds an entry after the last one, which is complete with that.
    pub(crate) fn push(&self, kind: EntryKind) {
        self.close_stream();
        self.add(kind);
    }

    fn add(&self, kind: EntryKind) {
        let entry = self.entry(kind);
        let mut state = self.state.borrow_mut();
        if let Some(history) = &mut state.history {
            history.push(entry);
            return;
        }
        drop(state);
        self.entries.update(|entries| entries.push(entry));
    }

    /// Adds what the user has just sent, also while the history before it is read.
    pub(crate) fn push_sent(
        &self,
        text: String,
        images: Vec<PromptImage>,
    ) -> UserEntry {
        if self.state.borrow().history.is_none() {
            self.close_stream();
        }
        let user = UserEntry {
            content: self.streamed(text, false),
            images: self.scope.create_rw_signal(images),
            message_id: self.scope.create_rw_signal(None),
        };
        let entry = self.entry(EntryKind::User(user));
        self.entries.update(|entries| entries.push(entry));
        user
    }

    /// Takes out the entry `from` and those after it, and returns them.
    pub(crate) fn truncate(&self, from: EntryId) -> Vec<Entry> {
        let at = self.entries.with_untracked(|entries| {
            entries.iter().rposition(|entry| entry.id == from)
        });
        let removed = at
            .and_then(|at| self.entries.try_update(|entries| entries.split_off(at)));
        removed.unwrap_or_default()
    }

    /// Takes entries out.
    pub(crate) fn retain(&self, keep: impl Fn(&EntryKind) -> bool) {
        if let Some(history) = &mut self.state.borrow_mut().history {
            history.retain(|entry| keep(&entry.kind));
        }
        let all = self
            .entries
            .with_untracked(|entries| entries.iter().all(|entry| keep(&entry.kind)));
        if !all {
            self.entries
                .update(|entries| entries.retain(|entry| keep(&entry.kind)));
        }
    }

    /// The plan it has.
    pub(crate) fn plan(&self) -> Option<RwSignal<Vec<PlanEntry>>> {
        self.entries.with_untracked(|entries| {
            entries.iter().rev().find_map(|entry| match entry.kind {
                EntryKind::Plan(plan) => Some(plan),
                _ => None,
            })
        })
    }

    fn streamed(&self, text: String, streaming: bool) -> StreamedText {
        StreamedText {
            text: self.scope.create_rw_signal(text),
            streaming: self.scope.create_rw_signal(streaming),
        }
    }

    /// Adds a piece of a message: to the last entry when it is of the same message, or to a new
    /// one.
    pub(crate) fn append(
        &self,
        speaker: Speaker,
        message_id: Option<String>,
        content: &ContentBlock,
    ) {
        let image = match content {
            ContentBlock::Image(image) if speaker == Speaker::User => {
                PromptImage::received(image)
            }
            _ => None,
        };
        let text = match (speaker, content) {
            (Speaker::User, ContentBlock::ResourceLink(file)) => {
                mention::linked(file).unwrap_or_else(|| chunk_text(content))
            }
            _ if image.is_some() => String::new(),
            _ => chunk_text(content),
        };
        let continues = self.state.borrow().streaming.as_ref().is_some_and(|s| {
            s.speaker == speaker
                && (s.message_id.is_none()
                    || message_id.is_none()
                    || s.message_id == message_id)
        });
        if !continues {
            self.close_stream();
            let content = self.streamed(String::new(), true);
            let mut collapsed = None;
            let images = self.scope.create_rw_signal(Vec::new());
            self.add(match speaker {
                Speaker::Thought => {
                    let signal = self.scope.create_rw_signal(false);
                    collapsed = Some(signal);
                    EntryKind::Thought(ThoughtEntry {
                        content,
                        collapsed: signal,
                    })
                }
                Speaker::User => EntryKind::User(UserEntry {
                    content,
                    images,
                    message_id: self.scope.create_rw_signal(message_id.clone()),
                }),
                Speaker::Assistant => EntryKind::Assistant(content),
            });
            self.state.borrow_mut().streaming = Some(Streaming {
                speaker,
                message_id: message_id.clone(),
                content,
                collapsed,
                images,
                pending: String::new(),
            });
        }
        if let Some(streaming) = &mut self.state.borrow_mut().streaming {
            if streaming.message_id.is_none() {
                streaming.message_id = message_id;
            }
            streaming.pending.push_str(&text);
            if let Some(image) = image {
                streaming.images.update(|images| images.push(image));
            }
        }
        self.schedule_flush();
    }

    fn schedule_flush(&self) {
        // The history is shown when it is complete.
        if self.state.borrow().history.is_some() {
            return;
        }
        let Some(interval) = self.coalesce else {
            return self.flush();
        };
        if std::mem::replace(&mut self.state.borrow_mut().flush_scheduled, true) {
            return;
        }
        let this = self.clone();
        Timer::after(interval, move || {
            this.state.borrow_mut().flush_scheduled = false;
            this.flush();
        });
    }

    /// Writes streamed text that is still being coalesced to its signal.
    pub(crate) fn flush(&self) {
        let pending = self.state.borrow_mut().streaming.as_mut().map(|streaming| {
            (
                streaming.content.text,
                std::mem::take(&mut streaming.pending),
            )
        });
        if let Some((signal, text)) = pending
            && !text.is_empty()
            // The thread may have been closed before the timer.
            && signal.try_update(|current| current.push_str(&text)).is_none()
        {
            tracing::debug!("agent_ui: text of a closed thread");
        }
    }

    /// Completes the entry that receives streamed text, if there is one.
    pub(crate) fn close_stream(&self) {
        self.flush();
        let streaming = self.state.borrow_mut().streaming.take();
        if let Some(streaming) = streaming {
            streaming.content.streaming.set(false);
            if let Some(collapsed) = streaming.collapsed {
                collapsed.set(true);
            }
        }
    }

    pub(crate) fn snapshot(&self) -> Vec<EntrySnapshot> {
        self.flush();
        self.entries
            .with_untracked(|entries| entries.iter().map(Entry::snapshot).collect())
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
