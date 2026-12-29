//! One thread: what the list knows about it, and when it is open, its transcript and its Claude.
//!
//! The state of a thread arises here and only here, from what Claude says.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use claude_agent::{
    Assistant, Conversation, Event, Message, Permission, Session, StreamEvent,
    System, TurnResult,
};
use domain::{
    Chat, ChatOptions, ClaudeState, ContextUse, Item, ItemContent, ItemId, Mode,
    Outcome, PermissionRequest, Thread, ThreadDetail, ThreadId, ThreadStatus,
    WorkspaceId,
};
use parking_lot::Mutex;
use serde_json::Value;
use store::ThreadMeta;

use crate::transcript::TranscriptReader;
use crate::transcript::tool;

/// The name of a thread nobody has written anything to yet.
pub(super) const NEW_THREAD: &str = "New thread";

/// A longer name is cut, Claude Code takes for it the whole first message.
const TITLE_LENGTH: usize = 120;

/// The tool by which Claude asks the user to choose. The window has no form for it yet.
const QUESTION_TOOL: &str = "AskUserQuestion";

/// Claude reads it in place of the answer to its question, and goes on.
const NO_QUESTIONS: &str = "The user cannot see this form. Ask the question as a plain text at the \
     end of your answer, the user will write back.";

/// Claude reads it when the user says no.
pub(super) const NOT_ALLOWED: &str = "The user did not allow this. Do not try it another way, ask what to do instead.";

/// A thread that the window was told about. It lives until its workspace is removed.
pub(super) struct Talk {
    pub id: ThreadId,
    pub state: Mutex<State>,
    /// Held while the stored conversation is read, so that it is read once.
    pub reading: Mutex<()>,
    /// Held while Claude starts, so that it starts once. The conversation can be read meanwhile.
    pub opening: Mutex<()>,
    /// Held while a message is sent, and by who hands over what Claude says: the answer must not come
    /// before the message.
    pub order: Mutex<()>,
    /// Held while what is known of it is written to the store, so that the last write is the last state.
    pub saving: Mutex<()>,
}

pub(super) struct State {
    pub workspace: WorkspaceId,
    pub thread: Thread,
    /// Claude Code has no conversation of it on the disk yet.
    pub is_new: bool,
    /// The name the user gave it before there was a conversation to name.
    pub title_to_give: Option<String>,
    /// The message that is being written.
    pub draft: String,
    /// `None` until the conversation is read.
    pub reader: Option<TranscriptReader>,
    pub claude: ClaudeState,
    pub session: Option<Arc<Session>>,
    /// Grows with each session, so that the words of an older one are not taken for those of this one.
    pub session_number: u64,
    /// The user has written something in this session.
    pub is_used: bool,
    /// The message that waits until Claude starts.
    pub sending: Option<String>,
    /// The user has stopped it before it was sent.
    pub is_cancelled: bool,
    /// The id of the last message, until the turn that answers it ends.
    asked_by: Option<String>,
    /// The last message and its id, until Claude begins to answer. Claude Code need not have it on the
    /// disk before that.
    unanswered: Option<(String, String)>,
    is_working: bool,
    has_failed: bool,
    pub permissions: VecDeque<Permission>,
    /// How many commands and subagents run in the background.
    background: usize,
    /// Since when nobody looks at it and it does nothing.
    pub quiet_since: Option<Instant>,
    /// Another thing is known of it than what the store has.
    pub is_unsaved: bool,
}

impl Talk {
    pub fn new(workspace: WorkspaceId, thread: Thread, is_new: bool) -> Self {
        Self {
            id: thread.id.clone(),
            state: Mutex::new(State {
                workspace,
                thread,
                is_new,
                title_to_give: None,
                draft: String::new(),
                reader: None,
                claude: ClaudeState::Off,
                session: None,
                session_number: 0,
                is_used: false,
                sending: None,
                is_cancelled: false,
                asked_by: None,
                unanswered: None,
                is_working: false,
                has_failed: false,
                permissions: VecDeque::new(),
                background: 0,
                quiet_since: None,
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
        if !self.permissions.is_empty() {
            ThreadStatus::Waiting
        } else if self.is_working || self.sending.is_some() {
            ThreadStatus::Working
        } else if self.has_failed {
            ThreadStatus::Failed
        } else {
            ThreadStatus::Idle
        }
    }

    /// Whether Claude is in the middle of a turn.
    pub fn is_busy(&self) -> bool {
        matches!(self.status(), ThreadStatus::Working | ThreadStatus::Waiting)
    }

    /// Whether the end of its Claude would end something that runs.
    pub(crate) fn has_work(&self) -> bool {
        self.is_busy() || self.background > 0
    }

    /// Nothing was written to it, not even a part of a message.
    pub(crate) fn is_blank(&self) -> bool {
        self.is_new && !self.is_used && !self.has_work() && self.written().is_empty()
    }

    /// What would be lost with this process: the message on its way and the one being written.
    fn written(&self) -> String {
        let sent = self.unanswered.as_ref().map(|(_, text)| text);
        joined(self.sending.as_ref().or(sent), &self.draft)
    }

    pub fn meta(&self) -> ThreadMeta {
        ThreadMeta {
            thread: self.thread.id.clone(),
            workspace: Some(self.workspace.clone()),
            cwd: self.thread.cwd.clone(),
            unread: self.thread.unread,
            draft: self.written(),
            created: self.is_new.then_some(self.thread.created),
        }
    }

    pub fn detail(&self) -> ThreadDetail {
        let mut items = self
            .reader
            .as_ref()
            .map(|reader| reader.items().to_vec())
            .unwrap_or_default();
        // The message is seen at once, though Claude is only starting.
        items.extend(self.sending.as_ref().map(|text| {
            Arc::new(Item {
                id: ItemId::new("sending"),
                time: None,
                content: ItemContent::User(text.clone()),
            })
        }));
        let request = self
            .permissions
            .front()
            .map(|permission| PermissionRequest {
                id: permission.id.to_string(),
                tool: permission.tool_name.clone(),
                input: tool::parameters(&permission.tool_name, &permission.input),
                cwd: self.thread.cwd.clone(),
            });
        ThreadDetail {
            thread: self.thread.clone(),
            items,
            chat: Some(Chat {
                options: ChatOptions {
                    mode: Mode::Manual,
                    ..ChatOptions::default()
                },
                // `Feature::ThreadControls` is not offered, so nobody shows it.
                context: ContextUse { used: 0, max: 0 },
                request,
                queue: Vec::new(),
                claude: self.claude.clone(),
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

    /// Claude Code has taken the message over, but nobody knows yet whether it has read it.
    pub fn sent(&mut self, id: String, text: String) {
        let now = SystemTime::now();
        self.reader.get_or_insert_default().sent(&id, &text, now);
        if self.is_new
            && self.thread.title == NEW_THREAD
            && let Some(title) = title(&text)
        {
            self.thread.title = title;
        }
        self.thread.modified = now;
        // Claude Code takes it back from the archive by itself.
        self.thread.archived = false;
        self.sending = None;
        self.asked_by = Some(id.clone());
        self.unanswered = Some((id, text));
        self.is_working = true;
        self.has_failed = false;
        self.is_used = true;
        self.is_unsaved = true;
    }

    /// The message was not sent. It is a draft again, until the window takes it over.
    pub(crate) fn not_sent(&mut self) {
        let text = self.sending.take();
        self.draft = joined(text.as_ref(), &self.draft);
        self.is_unsaved = true;
    }

    /// Returns the message that Claude has not taken, when there is one.
    pub fn hear(&mut self, event: Event) -> Option<String> {
        match event {
            Event::Message(message) => self.read(&message),
            Event::Permission(permission)
                if permission.tool_name == QUESTION_TOOL =>
            {
                tracing::info!(
                    thread = self.thread.id.as_str(),
                    "a question of Claude was turned into a text"
                );
                permission.deny(NO_QUESTIONS);
            }
            Event::Permission(permission) => self.permissions.push_back(permission),
            Event::Withdrawn(id) => self.permissions.retain(|it| it.id != id),
            // It was not asked for. Dropped, it is a no.
            Event::Elicitation(_) => {}
            Event::Closed(error) => {
                self.session = None;
                return self.close(error.as_deref());
            }
        }
        None
    }

    fn read(&mut self, message: &Message) {
        self.reader.get_or_insert_default().read(message);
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
        let outcome = self.reader.as_ref().and_then(TranscriptReader::outcome);
        self.has_failed = outcome == Some(Outcome::Failed);
        self.thread.modified = SystemTime::now();
    }

    fn news(&mut self, news: &System) {
        let number = |name: &str| news.other.get(name).and_then(Value::as_u64);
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
            "background_tasks_changed" => {
                let tasks = news.other.get("tasks").and_then(Value::as_array);
                self.background = tasks.map_or(0, Vec::len);
            }
            _ => {}
        }
    }

    /// Its Claude has ended, with an error when that was not on purpose. Returns the message that it
    /// has not taken.
    pub fn close(&mut self, error: Option<&str>) -> Option<String> {
        let was_working = std::mem::take(&mut self.is_working);
        self.permissions.clear();
        self.background = 0;
        self.asked_by = None;
        self.claude = ClaudeState::Off;
        let unanswered = self.unanswered.take();
        let returned = unanswered.filter(|_| was_working).map(|(id, text)| {
            if let Some(reader) = &mut self.reader {
                reader.take_back(&id);
            }
            self.draft = joined(Some(&text), &self.draft);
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
        self.claude = ClaudeState::Off;
        self.is_used = false;
        self.background = 0;
        self.session_number += 1;
        self.session.take()
    }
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
fn joined(first: Option<&String>, second: &str) -> String {
    match first {
        None => second.to_string(),
        Some(first) if second.is_empty() => first.clone(),
        Some(first) => format!("{first}\n{second}"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use domain::ProfileId;
    use serde_json::json;

    use super::*;

    /// A thread whose session has said these messages after `Fix it` was sent.
    fn after(messages: &[Value]) -> State {
        let now = SystemTime::now();
        let thread = Thread {
            id: ThreadId::new("a"),
            profile: ProfileId::new("main"),
            title: NEW_THREAD.into(),
            cwd: PathBuf::from("/app"),
            project: None,
            status: ThreadStatus::Idle,
            created: now,
            modified: now,
            archived: false,
            unread: false,
        };
        let talk = Talk::new(WorkspaceId::new("w"), thread, true);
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
        assert_eq!(joined(None, "now"), "now");
        assert_eq!(joined(Some(&first), ""), "Fix it");
        assert_eq!(joined(Some(&first), "now"), "Fix it\nnow");
    }
}
