//! One thread: what the list knows about it, and when it is open, its transcript and its Claude.
//!
//! The state of a thread arises here and only here, from what Claude says.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use claude_agent::{
    Assistant, ContextUsage, Conversation, Elicitation, Event, Message, Session,
    StreamEvent, System, TurnResult, Usage,
};
use parking_lot::Mutex;
use serde_json::Value;
use transcript::{Item, ItemContent, ItemId, Outcome};
use workspace::WorkspaceId;

use crate::accounts::Account;
use crate::choices::{mode_named, written};
use crate::queue::{
    Hold, Moment, Next, Queue, Queued, SendMode, ends_with_question, joined,
};
use crate::request::Asked;
use crate::table::{Meta, Waiting};
use crate::{
    Chat, ChatOptions, ClaudeState, ContextUse, Decision, Error, Mode, Model,
    Preset, ProfileId, SystemText, Thread, ThreadDetail, ThreadId, ThreadStatus,
};

/// The name of a thread nobody has written anything to yet.
pub(crate) const NEW_THREAD: &str = "New thread";

/// A longer name is cut, Claude Code takes for it the whole first message.
const TITLE_LENGTH: usize = 120;

/// Why the queue waits for the user.
pub(crate) const STOPPED: &str = "Claude was stopped";
pub(crate) const NOT_SENT: &str = "The message could not be sent";
const FAILED: &str = "The last answer has failed";
const ENDED: &str = "Claude has ended";
const RESTARTED: &str = "Aigent was closed meanwhile";

/// How long Claude may take to begin speaking by itself after something has ended in the background. It
/// takes it milliseconds, and mostly it says by itself that it will not.
const SETTLING: Duration = Duration::from_secs(2);

/// A thread that the window was told about. It lives until its workspace is removed.
pub(crate) struct Talk {
    pub id: ThreadId,
    pub state: Mutex<State>,
    /// Held while the stored conversation is read, so that it is read once.
    pub reading: Mutex<()>,
    /// Held while Claude starts, so that it starts once. The conversation can be read meanwhile.
    pub opening: Mutex<()>,
    /// Held while a message is sent, and by who hands over what Claude says: the answer must not come
    /// before the message.
    pub order: Mutex<()>,
    /// Held while what is known of it is written to the database, so that the last write is the last state.
    pub saving: Mutex<()>,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "the user, the database and the session change them apart from each other"
)]
pub(crate) struct State {
    pub workspace: WorkspaceId,
    pub thread: Thread,
    /// Where the conversation is, or will be.
    pub account: Arc<Account>,
    /// The profile that it was made under, also when there is no such one now. `None` when it is not known.
    pub made_under: Option<ProfileId>,
    /// Claude Code has no conversation of it on the disk yet.
    pub is_new: bool,
    /// The name the user gave it before there was a conversation to name.
    pub title_to_give: Option<String>,
    /// The message that is being written.
    pub draft: String,
    /// `None` until the conversation is read.
    pub reader: Option<transcript::Reader>,
    pub claude: ClaudeState,
    pub session: Option<Arc<Session>>,
    /// Grows with each session, so that the words of an older one are not taken for those of this one.
    pub session_number: u64,
    /// The user has written something in this session.
    pub is_used: bool,
    /// The message that waits until Claude starts, or is just being handed over.
    pub sending: Option<String>,
    /// Those of the queue that are being sent, they go back there when they are not sent.
    leaving: Vec<Queued>,
    /// The user has stopped it before it was sent.
    pub is_cancelled: bool,
    /// The id of the last message, until the turn that answers it ends.
    asked_by: Option<String>,
    /// The last message and its id, until Claude begins to answer. Claude Code need not have it on the
    /// disk before that.
    unanswered: Option<(String, String)>,
    is_working: bool,
    /// The user has stopped the turn and it has not ended yet.
    is_stopping: bool,
    has_failed: bool,
    /// The last answer ends with a question.
    has_question: bool,
    /// Until when Claude can begin to speak by itself, `None` when it will not.
    settles: Option<Instant>,
    /// Claude Code says when it begins and ends to work, so the wait for it need not run out.
    says_when_done: bool,
    /// What was chosen, it holds after a restart too.
    pub options: ChatOptions,
    /// The mode of the running Claude, it can change it by itself.
    mode: Option<Mode>,
    /// The mode that came with a yes for good, it ends with this Claude.
    granted: Option<Mode>,
    asked: VecDeque<Asked>,
    /// The tasks of the subagents, by their ids.
    agents: HashMap<String, String>,
    pub queue: Queue,
    pub context: Option<ContextUse>,
    pub note: Option<String>,
    /// How many commands and subagents run in the background.
    background: usize,
    /// Since when nobody looks at it and it does nothing.
    pub quiet_since: Option<Instant>,
    /// The preset of new threads when it was made.
    pub made_with: Option<Preset>,
    /// Another thing is known of it than what the database has.
    pub is_unsaved: bool,
}

impl Talk {
    pub fn new(
        workspace: WorkspaceId,
        thread: Thread,
        account: Arc<Account>,
        is_new: bool,
    ) -> Self {
        Self {
            id: thread.id.clone(),
            state: Mutex::new(State {
                workspace,
                thread,
                account,
                made_under: None,
                is_new,
                title_to_give: None,
                draft: String::new(),
                reader: None,
                claude: ClaudeState::Off,
                session: None,
                session_number: 0,
                is_used: false,
                sending: None,
                leaving: Vec::new(),
                is_cancelled: false,
                asked_by: None,
                unanswered: None,
                is_working: false,
                is_stopping: false,
                has_failed: false,
                has_question: false,
                settles: None,
                says_when_done: false,
                options: ChatOptions::default(),
                mode: None,
                granted: None,
                asked: VecDeque::new(),
                agents: HashMap::new(),
                queue: Queue::default(),
                context: None,
                note: None,
                background: 0,
                quiet_since: None,
                made_with: None,
                is_unsaved: false,
            }),
            reading: Mutex::new(()),
            opening: Mutex::new(()),
            order: Mutex::new(()),
            saving: Mutex::new(()),
        }
    }
}

impl State {
    pub fn status(&self) -> ThreadStatus {
        if !self.asked.is_empty() {
            ThreadStatus::Waiting
        } else if self.is_in_turn() || self.alarm().is_some() {
            ThreadStatus::Working
        } else if self.has_failed {
            ThreadStatus::Failed
        } else {
            ThreadStatus::Idle
        }
    }

    /// Whether Claude is in the middle of a turn. A subagent in the background can ask for something after
    /// its end, then a message need not wait.
    pub(crate) fn is_in_turn(&self) -> bool {
        self.is_working
            || self.sending.is_some()
            || self.queue.messages.iter().any(Queued::is_given)
    }

    fn moment(&self) -> Moment {
        Moment {
            is_in_turn: self.is_in_turn(),
            takes_more: self.is_working
                && !self.is_stopping
                && self.sending.is_none()
                && self.session.is_some(),
            has_request: !self.asked.is_empty(),
            background: self.background,
            is_settling: self.settles.is_some_and(|it| it > Instant::now()),
            has_question: self.has_question,
        }
    }

    /// When the queue can go on, if Claude says nothing until then. `None` when it does not wait for that.
    pub(crate) fn alarm(&self) -> Option<Instant> {
        let first = self.queue.messages.first()?;
        let hold = self.queue.waits_for(first, &self.moment());
        self.settles.filter(|_| hold == Some(Hold::Settling))
    }

    /// Nothing holds the queue any more, only nobody was there to see it.
    pub(crate) fn is_due(&self) -> bool {
        let first = self.queue.messages.first();
        first.is_some_and(|it| self.queue.waits_for(it, &self.moment()).is_none())
    }

    /// Whether it works or waits for the user.
    pub fn is_busy(&self) -> bool {
        matches!(self.status(), ThreadStatus::Working | ThreadStatus::Waiting)
    }

    /// Whether the end of its Claude would end something that runs.
    pub(crate) fn has_work(&self) -> bool {
        self.is_busy() || self.background > 0
    }

    /// Nothing was written to it, not even a part of a message.
    pub(crate) fn is_blank(&self) -> bool {
        self.is_new
            && !self.is_used
            && !self.has_work()
            && self.written().is_empty()
            && self.queue.messages.is_empty()
    }

    /// Something was said in it, or is on its way.
    fn has_begun(&self) -> bool {
        let has_items = self
            .reader
            .as_ref()
            .is_some_and(|it| !it.items().is_empty());
        !self.is_new
            || self.is_used
            || self.has_work()
            || self.unanswered.is_some()
            || !self.queue.messages.is_empty()
            || has_items
    }

    /// Takes over the text for the system prompt, unless the conversation has begun without it. Claude gets it
    /// only when it starts, so one that runs already is returned: it has to start again.
    pub(crate) fn begin_with(
        &mut self,
        system: Option<&SystemText>,
    ) -> Option<Arc<Session>> {
        if self.has_begun() || self.options.system.as_ref() == system {
            return None;
        }
        self.options.system = system.cloned();
        self.is_unsaved = true;
        self.session.is_some().then(|| self.put_away()).flatten()
    }

    /// What would be lost with this process: the message on its way and the one being written.
    fn written(&self) -> String {
        let sent = self.unanswered.as_ref().map(|(_, text)| text);
        before(self.sending.as_ref().or(sent), &self.draft)
    }

    pub fn meta(&self) -> Meta {
        Meta {
            thread: self.thread.id.clone(),
            workspace: Some(self.workspace.clone()),
            cwd: self.thread.cwd.clone(),
            unread: self.thread.unread,
            draft: self.written(),
            created: self.is_new.then_some(self.thread.created),
            options: written(&self.options),
            queue: self
                .queue
                .messages
                .iter()
                .map(|it| Waiting {
                    text: it.text.clone(),
                    mode: it.mode,
                })
                .collect(),
            // What is written first stays, the settings can be broken just now.
            profile: Some(self.made_under.as_ref().unwrap_or(&self.thread.profile))
                .cloned(),
            config_dir: Some(self.account.folder.clone()),
        }
    }

    pub fn detail(&self, models: Arc<Vec<Model>>) -> ThreadDetail {
        let mut items = self
            .reader
            .as_ref()
            .map_or_default(|reader| reader.items().to_vec());
        // The message is seen at once, though Claude is only starting.
        items.extend(self.sending.as_ref().map(|text| {
            Arc::new(Item {
                id: ItemId::new("sending"),
                time: None,
                content: ItemContent::User(text.clone()),
            })
        }));
        ThreadDetail {
            thread: self.thread.clone(),
            items,
            chat: Some(Chat {
                options: ChatOptions {
                    mode: self.mode.unwrap_or(self.options.mode),
                    ..self.options.clone()
                },
                models,
                context: self.context.clone(),
                requests: self.asked.iter().map(|it| it.request.clone()).collect(),
                queue: self.queue.clone(),
                moment: self.moment(),
                claude: self.claude.clone(),
                note: self.note.clone(),
            }),
            draft: self.draft.clone(),
        }
    }

    /// Takes over what Claude Code knows about the conversation.
    pub(crate) fn learn(&mut self, stored: &Conversation) {
        self.is_new = false;
        if let Some(title) = title(&stored.summary) {
            self.thread.title = title;
        }
        self.thread.archived = stored.archived;
        if let Some(modified) = stored.last_modified {
            self.thread.modified = modified;
        }
        if let Some(created) = stored.created_at {
            self.thread.created = created;
        }
    }

    /// A message is on its way.
    pub fn begin(&mut self, text: String) {
        self.is_cancelled = false;
        self.sending = Some(text);
        // The user goes on, and what waits goes on with it.
        self.queue.held = None;
        self.has_question = false;
        self.is_unsaved = true;
    }

    /// Claude Code has taken the message over, but nobody knows yet whether it has read it.
    pub fn sent(&mut self, id: String, text: String) {
        self.sending = None;
        self.leaving.clear();
        self.begin_turn(id, text);
    }

    /// The message of the user begins a turn.
    fn begin_turn(&mut self, id: String, text: String) {
        let now = SystemTime::now();
        let reader = self.reader.get_or_insert_default();
        reader.sent(&id, &text, now);
        self.note = None;
        if self.is_new
            && self.thread.title == NEW_THREAD
            && let Some(title) = title(&text)
        {
            self.thread.title = title;
        }
        self.thread.modified = now;
        // Claude Code takes it back from the archive by itself.
        self.thread.archived = false;
        self.asked_by = Some(id.clone());
        self.unanswered = Some((id, text));
        self.is_working = true;
        self.is_stopping = false;
        self.has_failed = false;
        self.has_question = false;
        self.settles = None;
        self.is_used = true;
        self.is_unsaved = true;
    }

    /// The message was not sent. It is a draft again, until the window takes it over, or those of the queue
    /// that it was made of are the first ones there.
    pub(crate) fn not_sent(&mut self, why: &'static str) {
        let text = self.sending.take();
        let leaving = std::mem::take(&mut self.leaving);
        if leaving.is_empty() {
            self.draft = before(text.as_ref(), &self.draft);
        } else {
            self.queue.give_back(leaving);
        }
        self.queue.hold(why);
        self.is_unsaved = true;
    }

    /// The user stops what Claude does. What waits goes on only with the next message.
    pub(crate) fn stop(&mut self) {
        self.is_cancelled = self.sending.is_some();
        self.is_stopping = self.is_working;
        self.queue.hold(STOPPED);
    }

    // The queue

    /// The user sends a message. Returns whether it is to be sent at once, otherwise it waits.
    pub(crate) fn send(&mut self, text: String, mode: SendMode) -> bool {
        let moment = self.moment();
        let goes_on = mode != SendMode::WhenDone;
        let is_free = self.queue.messages.is_empty()
            && self.queue.holds(mode, &moment).is_none();
        if !moment.is_in_turn && (goes_on || is_free) {
            self.begin(text);
            return true;
        }
        self.is_unsaved = true;
        if goes_on && self.queue.held.is_some() {
            // What was stopped is only ending. The new message is the one that goes on.
            self.queue.push_first(mode, text);
        } else {
            self.queue.push(mode, text);
        }
        false
    }

    /// The queue as it was at the end of the last run. It waits, the user need not remember it.
    pub(crate) fn restore_queue(&mut self, queue: Vec<Waiting>) {
        for Waiting { text, mode } in queue {
            self.queue.push(mode, text);
        }
        self.queue.hold(RESTARTED);
    }

    pub(crate) fn take_queued(&mut self, id: u64) -> Option<String> {
        let taken = self.queue.take(id)?;
        self.is_unsaved = true;
        Some(taken)
    }

    /// The message that is to be sent or handed over now.
    pub(crate) fn go_on(&mut self) -> Option<Next> {
        let next = self.queue.next(&self.moment())?;
        if let Next::Begin(messages) = &next {
            self.begin(joined(messages));
            self.leaving.clone_from(messages);
        }
        Some(next)
    }

    /// Claude has read the message, or begins with it now. One that was not handed over is not meant.
    fn read_queued(&mut self, id: &str) {
        let Some(text) = self.queue.read(id) else {
            return;
        };
        self.is_unsaved = true;
        if self.is_working {
            let reader = self.reader.get_or_insert_default();
            reader.taken_in(id, &text, SystemTime::now());
        } else {
            // The turn has ended before Claude got to it, and this is the next one.
            self.begin_turn(id.to_string(), text);
        }
    }

    /// What became of a message, in the words of Claude Code.
    fn learn_fate(&mut self, news: &Value) {
        let Some(id) = news["command_uuid"].as_str() else {
            return;
        };
        match news["state"].as_str() {
            Some("started") => self.read_queued(id),
            // By a stop. The user decides what is next.
            Some("cancelled") if self.queue.returned(id) => {
                self.queue.hold(STOPPED);
            }
            _ => {}
        }
    }

    // The options and the requests

    /// Takes over what the user has chosen, once Claude has it too.
    pub fn choose(&mut self, options: ChatOptions, is_mode: bool) {
        if is_mode {
            self.granted = None;
            self.mode = self.session.is_some().then_some(options.mode);
        }
        self.options = options;
        self.is_unsaved = true;
    }

    /// Claude works in this mode now. It ends the one of plans by itself, for example.
    pub(crate) fn mode_is(&mut self, mode: Mode) {
        self.mode = Some(mode);
        // What was allowed until the end of this Claude is not allowed to the next one.
        if self.granted != Some(mode) && self.options.mode != mode {
            self.options.mode = mode;
            self.is_unsaved = true;
        }
    }

    /// Hands the answer of the user over to Claude.
    pub fn answer(
        &mut self,
        request: &str,
        decision: &Decision,
    ) -> Result<(), Error> {
        let mut asked = self.asked.iter();
        let index = asked.position(|it| it.request.id == request);
        let index = index.ok_or(Error::NotAsked)?;
        if !self.asked[index].takes(decision) {
            return Err(Error::WrongAnswer);
        }
        if let Some(asked) = self.asked.remove(index) {
            if *decision == Decision::AllowAlways {
                self.granted = asked.granted_mode().or(self.granted);
            }
            asked.answer(decision);
        }
        Ok(())
    }

    /// Returns the message that Claude has not taken, when there is one.
    pub fn hear(&mut self, event: Event) -> Option<String> {
        match event {
            Event::Message(message) => self.read(&message),
            Event::Permission(permission) => {
                let agent = permission.other.get("agentID").and_then(Value::as_str);
                let asker = agent.map(|id| {
                    let task = self.agents.get(id).cloned();
                    task.unwrap_or_else(|| "a subagent".to_string())
                });
                self.asked
                    .extend(Asked::new(permission, asker, &self.thread.cwd));
            }
            Event::Withdrawn(id) => {
                let id = id.to_string();
                self.asked.retain(|it| it.request.id != id);
            }
            Event::Elicitation(form) => self.decline(form),
            Event::Closed(error) => {
                self.session = None;
                return self.close(error.as_deref());
            }
        }
        None
    }

    /// The window has no forms for servers yet, so the server goes on without it.
    fn decline(&mut self, form: Elicitation) {
        tracing::info!(
            thread = self.thread.id.as_str(),
            server = form.server_name,
            "a form of an MCP server was declined"
        );
        let what = match form.url {
            Some(_) => "to open a page",
            None => "to fill in a form",
        };
        self.note = Some(format!(
            "The MCP server {} wanted you {what}, which Aigent cannot do yet, so it was declined. It said: {}",
            form.server_name, form.message
        ));
        form.decline();
    }

    fn read(&mut self, message: &Message) {
        for id in read_with(message) {
            self.read_queued(id);
        }
        self.reader.get_or_insert_default().read(message);
        self.learn_use(message);
        match message {
            // A subagent in the background can speak after the turn has ended.
            Message::Assistant(Assistant {
                parent_tool_use_id: None,
                ..
            })
            | Message::Stream(StreamEvent {
                parent_tool_use_id: None,
                ..
            }) => {
                self.is_working = true;
                self.has_failed = false;
                self.claude = ClaudeState::Ready;
                self.is_unsaved |= self.unanswered.take().is_some();
            }
            Message::Result(result) => self.end_turn(result),
            Message::System(news) => self.news(news),
            Message::Other(news) if news["type"] == "command_lifecycle" => {
                self.learn_fate(news);
            }
            _ => {}
        }
    }

    fn end_turn(&mut self, result: &TurnResult) {
        self.claude = ClaudeState::Ready;
        // Claude can end a turn of its own, such as after a command in the background, while a message
        // is already on its way.
        if let Some(asked) = &self.asked_by
            && let Some(answered) = answered_by(result)
            && !answered.contains(&asked.as_str())
        {
            return;
        }
        self.asked_by = None;
        self.is_unsaved |= self.unanswered.take().is_some();
        self.is_working = false;
        if std::mem::take(&mut self.is_stopping) {
            // Claude Code has dropped them, whether it says so or not.
            self.queue.return_all();
        }
        if self.says_when_done {
            self.settle_later();
        }
        let answer = self.reader.as_ref().and_then(|it| it.last_answer());
        self.has_question = answer.is_some_and(ends_with_question);
        let outcome = self.reader.as_ref().and_then(transcript::Reader::outcome);
        self.has_failed = outcome == Some(Outcome::Failed);
        // By a message that is on its way the user has gone on already.
        if self.has_failed && self.sending.is_none() {
            self.queue.hold(FAILED);
        }
        self.thread.modified = SystemTime::now();
    }

    fn settle_later(&mut self) {
        self.settles = Some(Instant::now() + SETTLING);
    }

    /// Claude Code begins to work, or has finished all.
    fn learn_state(&mut self, state: &str) {
        self.says_when_done = true;
        match state {
            // It can be for a message that is just being sent, or Claude speaks by itself in a moment.
            "running" if self.settles.is_some() => self.settle_later(),
            "idle" => {
                self.settles = None;
                // A turn that nobody has asked for need not have a result.
                if self.asked_by.is_none() {
                    self.is_working = false;
                }
            }
            _ => {}
        }
    }

    /// Each answer says how much of the conversation Claude has read for it.
    pub(crate) fn learn_use(&mut self, message: &Message) {
        if let Message::Assistant(Assistant {
            message,
            parent_tool_use_id: None,
            ..
        }) = message
            && let Some(used) = tokens(&message.usage)
        {
            self.context.get_or_insert_default().used = used;
        }
    }

    fn news(&mut self, news: &System) {
        let number = |name: &str| news.other.get(name).and_then(Value::as_u64);
        let text = |name: &str| news.other.get(name).and_then(Value::as_str);
        // It comes at the start of each turn, and when the mode has changed.
        if let Some(mode) = text("permissionMode").and_then(mode_named) {
            self.mode_is(mode);
        }
        match news.subtype.as_str() {
            "api_retry" => {
                let (attempt, most) = (number("attempt"), number("max_retries"));
                let count = match attempt.zip(most) {
                    Some((attempt, most)) => format!(" ({attempt} of {most})"),
                    None => String::new(),
                };
                let why = match number("error_status") {
                    Some(status) => {
                        format!("The API refuses with the error {status}")
                    }
                    None => {
                        "The API cannot be reached, check the network".to_string()
                    }
                };
                self.claude = ClaudeState::Held(format!(
                    "{why}. Claude tries it again{count}"
                ));
            }
            "task_started" => {
                let (id, task) = (text("task_id"), text("description"));
                if let Some((id, task)) = id.zip(task) {
                    self.agents.insert(id.to_string(), task.to_string());
                }
            }
            "background_tasks_changed" => {
                let tasks = news.other.get("tasks").and_then(Value::as_array);
                // Claude Code has some of its own that run all the time.
                let counts = |it: &&Value| it["ambient"] != true;
                self.background =
                    tasks.map_or(0, |it| it.iter().filter(counts).count());
                self.settle_later();
            }
            "task_updated" | "task_notification" => self.settle_later(),
            // Each turn begins with it, also the one that Claude begins by itself.
            "init" => self.is_working |= self.is_used,
            "session_state_changed" => {
                self.learn_state(text("state").unwrap_or_default());
            }
            _ => {}
        }
    }

    /// Its Claude has ended, with an error when that was not on purpose. Returns the message that it
    /// has not taken.
    pub fn close(&mut self, error: Option<&str>) -> Option<String> {
        let was_working = std::mem::take(&mut self.is_working);
        self.queue.return_all();
        self.forget_claude();
        self.asked_by = None;
        self.queue.hold(ENDED);
        let unanswered = self.unanswered.take();
        let returned = unanswered.filter(|_| was_working).map(|(id, text)| {
            if let Some(reader) = &mut self.reader {
                reader.take_back(&id);
            }
            self.draft = before(Some(&text), &self.draft);
            text
        });
        self.is_unsaved = true;
        // Nothing was lost by the end of one that did nothing, the next message starts another.
        let words = error.filter(|_| was_working).map(|error| {
            format!("Claude has ended: {error}\nThe next message starts it again.")
        });
        if let Some(reader) = &mut self.reader {
            reader.close(words.as_deref());
        }
        self.has_failed |= words.is_some();
        returned
    }

    /// Whether there is something to put away and nothing that needs it.
    pub(crate) fn is_idle(&self) -> bool {
        !self.has_work()
            && self.claude != ClaudeState::Starting
            && (self.session.is_some() || self.is_only_read())
    }

    /// Whether its transcript can be read from the disk again. What a failure has said, and a
    /// conversation that is not on the disk, are only here.
    pub(crate) fn is_only_read(&self) -> bool {
        self.reader.is_some() && !self.is_new && !self.has_failed
    }

    /// Drops the transcript and Claude, both come back when somebody opens the thread. Returns what is to
    /// be dropped without the lock.
    pub(crate) fn put_away(&mut self) -> Option<Arc<Session>> {
        self.quiet_since = None;
        if self.is_only_read() {
            self.reader = None;
        }
        self.forget_claude();
        self.is_used = false;
        self.session_number += 1;
        self.session.take()
    }

    /// What was only of the Claude that does not run any more.
    fn forget_claude(&mut self) {
        self.claude = ClaudeState::Off;
        self.background = 0;
        self.is_stopping = false;
        self.settles = None;
        self.says_when_done = false;
        self.asked.clear();
        self.agents.clear();
        self.mode = None;
        self.granted = None;
    }
}

/// How much is in the context after an answer. `None` when Claude Code has answered by itself.
fn tokens(usage: &Usage) -> Option<u64> {
    let counts = [
        usage.input_tokens,
        usage.cache_creation_input_tokens,
        usage.cache_read_input_tokens,
        usage.output_tokens,
    ];
    let sum = counts.into_iter().flatten().sum();
    (sum > 0).then_some(sum)
}

/// What Claude Code says about its context, without the parts that are not in it.
pub(crate) fn context_use(usage: &ContextUsage) -> ContextUse {
    let parts = usage.other.get("categories").and_then(Value::as_array);
    let parts = parts.into_iter().flatten();
    let parts = parts.filter(|it| it["kind"] == "used").filter_map(|part| {
        let tokens = part["tokens"].as_u64().filter(|it| *it > 0)?;
        Some((part["name"].as_str()?.to_string(), tokens))
    });
    ContextUse {
        used: usage.total_tokens,
        max: Some(usage.max_tokens).filter(|it| *it > 0),
        parts: parts.collect(),
    }
}

/// The ids of the messages that Claude has read before it said this.
fn read_with(message: &Message) -> impl Iterator<Item = &str> {
    let fields = match message {
        Message::Assistant(Assistant { other, .. })
        | Message::Result(TurnResult { other, .. }) => Some(other),
        _ => None,
    };
    let ids = fields.and_then(|it| it.get("user_message_uuids")?.as_array());
    ids.into_iter().flatten().filter_map(Value::as_str)
}

/// The ids of the messages that a turn has answered, `None` when Claude Code does not say so.
fn answered_by(result: &TurnResult) -> Option<Vec<&str>> {
    if let Some(ids) = result.other.get("user_message_uuids") {
        let ids = ids.as_array()?.iter().filter_map(Value::as_str);
        return Some(ids.collect());
    }
    let id = result.other.get("user_message_uuid")?.as_str()?;
    Some(vec![id])
}

/// The beginning of the text in one line, as Claude Code makes it too. `None` when there is none.
fn title(text: &str) -> Option<String> {
    let mut title = String::new();
    for word in text.split_whitespace() {
        if !title.is_empty() {
            title.push(' ');
        }
        title.push_str(word);
        if let Some((end, _)) = title.char_indices().nth(TITLE_LENGTH) {
            title.truncate(end);
            title.push('…');
            break;
        }
    }
    (!title.is_empty()).then_some(title)
}

/// The message that comes back is before what was written meanwhile.
fn before(first: Option<&String>, second: &str) -> String {
    match first {
        None => second.to_string(),
        Some(first) if second.is_empty() => first.clone(),
        Some(first) => format!("{first}\n{second}"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;
    use crate::ProfileId;

    /// A thread whose session has said these messages after `Fix it` was sent.
    fn after(messages: &[Value]) -> State {
        let now = SystemTime::now();
        let thread = Thread {
            id: ThreadId::new("a"),
            profile: ProfileId::new("main"),
            title: NEW_THREAD.into(),
            cwd: PathBuf::from("/app"),
            status: ThreadStatus::Idle,
            created: now,
            modified: now,
            archived: false,
            unread: false,
        };
        let talk =
            Talk::new(WorkspaceId::new("w"), thread, Account::nowhere(), true);
        let mut state = talk.state.into_inner();
        state.sent("m1".into(), "Fix it".into());
        for message in messages {
            let message = serde_json::from_value(message.clone()).unwrap();
            assert_eq!(state.hear(Event::Message(message)), None);
        }
        state
    }

    #[test]
    fn a_retry_of_the_api_is_told_until_claude_goes_on() {
        let retry = |status: Value| {
            json!({
                "type": "system", "subtype": "api_retry", "attempt": 3, "max_retries": 10,
                "error_status": status, "error": "unknown",
            })
        };
        let held = |messages: &[Value]| match after(messages).claude {
            ClaudeState::Held(words) => words,
            other => panic!("{other:?}"),
        };
        let words = held(&[retry(Value::Null)]);
        assert!(words.contains("check the network"), "{words}");
        assert!(words.ends_with("(3 of 10)"), "{words}");
        assert!(held(&[retry(json!(529))]).contains("529"));

        let answer = json!({ "type": "assistant", "message": {
            "id": "a", "content": [{ "type": "text", "text": "Done" }],
        } });
        let state = after(&[retry(Value::Null), answer]);
        assert_eq!(state.claude, ClaudeState::Ready);
        assert_eq!(state.status(), ThreadStatus::Working);
    }

    #[test]
    fn only_the_turn_that_answers_the_message_ends_the_work() {
        let result = |answered: &str| json!({ "type": "result", "subtype": "success", "user_message_uuids": [answered] });
        let state = after(&[result("another")]);
        assert_eq!(state.status(), ThreadStatus::Working);
        assert_eq!(state.meta().draft, "Fix it", "Claude has not taken it yet");
        let state = after(&[result("another"), result("m1")]);
        assert_eq!(state.status(), ThreadStatus::Idle);
        assert_eq!(state.meta().draft, "");

        // A subagent in the background says something after the end, which is no new turn.
        let agent =
            json!({ "type": "assistant", "parent_tool_use_id": "t", "message": {} });
        let state = after(&[result("m1"), agent]);
        assert_eq!(state.status(), ThreadStatus::Idle);
    }

    #[test]
    fn a_turn_that_fails_late_does_not_hold_the_queue_of_the_next_message() {
        let failure = json!({
            "type": "result", "subtype": "error_during_execution", "is_error": true,
            "errors": ["Broken"], "user_message_uuids": ["m1"],
        });
        let mut state = after(&[]);
        state.queue.push(SendMode::AfterTurn, "later".into());
        let hear = |state: &mut State| {
            let message = serde_json::from_value(failure.clone()).unwrap();
            state.hear(Event::Message(message));
        };
        hear(&mut state);
        assert_eq!(state.queue.held, Some(FAILED));
        // The user goes on, and only then Claude tells of the end once more.
        state.begin("next".into());
        hear(&mut state);
        assert_eq!(state.queue.held, None);
    }

    /// A message that was handed over into the turn of `Fix it`, known as `m2`.
    fn with_given() -> State {
        let mut state = after(&[]);
        let id = state.queue.push(SendMode::Now, "And this".into());
        assert!(state.queue.given(id, "m2".into()));
        state
    }

    fn hear(state: &mut State, message: Value) {
        let message = serde_json::from_value(message).unwrap();
        assert_eq!(state.hear(Event::Message(message)), None);
    }

    fn said(state: &State) -> Vec<String> {
        let items = state.reader.as_ref().unwrap().items().iter();
        let users = items.filter_map(|it| match &it.content {
            ItemContent::User(text) => Some(text.clone()),
            _ => None,
        });
        users.collect()
    }

    #[test]
    fn a_message_is_read_also_when_only_the_answer_says_so() {
        for (answered, expected) in [
            (json!(["m1"]), ThreadStatus::Working),
            (json!(["m1", "m2"]), ThreadStatus::Idle),
        ] {
            let mut state = with_given();
            let count = answered.as_array().unwrap().len();
            let result = json!({ "type": "result", "subtype": "success", "user_message_uuids": answered });
            hear(&mut state, result);
            assert_eq!(said(&state).len(), count);
            // Claude Code begins another turn with the one that was not read.
            assert_eq!(state.status(), expected);
        }
    }

    #[test]
    fn what_claude_has_not_read_waits_after_its_end() {
        let mut state = with_given();
        let kept = state.meta().queue;
        assert_eq!(kept[0].text, "And this", "it is saved until it is read");
        state.close(Some("It fell"));
        assert_eq!(state.queue.held, Some(ENDED));
        assert!(!state.queue.messages[0].is_given());
        assert_eq!(
            said(&state),
            [] as [&str; 0],
            "the first one is a draft again"
        );
    }

    #[test]
    fn claude_speaks_by_itself_before_the_queue_goes_on() {
        let state_is = |state: &str| json!({ "type": "system", "subtype": "session_state_changed", "state": state });
        let task = json!({ "type": "system", "subtype": "task_notification" });
        let init = json!({ "type": "system", "subtype": "init" });
        let end = json!({ "type": "result", "subtype": "success" });
        let mut state = after(&[state_is("running"), end.clone()]);
        state.queue.push(SendMode::WhenDone, "last".into());
        // The turn is over, but Claude Code has not said that all is.
        assert!(state.alarm().is_some());
        assert_eq!(state.status(), ThreadStatus::Working);
        hear(&mut state, state_is("idle"));
        assert!(state.is_due());

        hear(&mut state, task);
        assert!(state.alarm().is_some() && !state.is_due());
        hear(&mut state, init);
        assert!(state.is_in_turn());
        hear(&mut state, end);
        hear(&mut state, state_is("idle"));
        assert!(state.is_due());
        assert_eq!(state.status(), ThreadStatus::Idle);
    }

    #[test]
    fn the_context_is_as_full_as_the_last_answer_says() {
        let answer = |usage: Value, agent: Value| json!({ "type": "assistant", "parent_tool_use_id": agent, "message": { "usage": usage } });
        let usage = json!({
            "input_tokens": 5, "cache_creation_input_tokens": 20,
            "cache_read_input_tokens": 100, "output_tokens": 7,
        });
        let first = answer(usage, Value::Null);
        // Claude Code answers some commands by itself, and a subagent has a context of its own.
        let own = answer(
            json!({ "input_tokens": 0, "output_tokens": 0 }),
            Value::Null,
        );
        let of_agent = answer(json!({ "input_tokens": 900 }), json!("t"));
        let used = |messages: &[Value]| after(messages).context.map(|it| it.used);
        assert_eq!(used(std::slice::from_ref(&own)), None);
        assert_eq!(used(&[first, own, of_agent]), Some(132));
    }

    #[test]
    fn a_context_whose_size_is_not_known_has_none() {
        let of = |most: u64| {
            let usage = json!({ "totalTokens": 50, "maxTokens": most });
            context_use(&serde_json::from_value(usage).unwrap()).max
        };
        assert_eq!([of(0), of(200)], [None, Some(200)]);
    }

    #[test]
    fn a_title_is_one_short_line() {
        assert_eq!(
            title("  Fix\n the\ttotal "),
            Some("Fix the total".to_string())
        );
        assert_eq!(title(" \n"), None);
        for long in ["ž".repeat(500), "ž ".repeat(500)] {
            let title = title(&long).unwrap();
            assert_eq!(title.chars().count(), TITLE_LENGTH + 1);
            assert!(title.ends_with('…'));
        }
    }

    #[test]
    fn a_message_that_comes_back_is_before_what_was_written_meanwhile() {
        let first = "Fix it".to_string();
        assert_eq!(before(None, "now"), "now");
        assert_eq!(before(Some(&first), ""), "Fix it");
        assert_eq!(before(Some(&first), "now"), "Fix it\nnow");
    }
}
