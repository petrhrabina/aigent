//! Messages of Claude as the items of a conversation. Without a process and without the window: it
//! takes one message after another, the same way from a live conversation and from a stored one, and
//! the same conversation gives the same items.
//!
//! Two things a stored conversation does not have: the numbers at the end of a turn, and the reason of
//! an end that Claude itself did not say, such as the limit of turns.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use claude_agent::{
    Assistant, Block, Content, Message, StreamEvent, System, TurnResult, User,
};
use serde_json::{Map, Value};

use crate::edits::{self, Latest};
use crate::items::Items;
use crate::turn::{self, Turn};
use crate::words::{self, Words};
use crate::{
    Item, ItemContent, ItemId, Outcome, Subagent, ToolState, ToolUse, TurnEnd, tool,
};

/// The model of what Claude Code says for Claude, for example that the API has refused a request.
const SYNTHETIC: &str = "<synthetic>";

/// What Claude Code puts in place of an answer that was not asked for.
const NO_ANSWER: &str = "No response requested.";

/// The field of a stored message that Claude has read inside of a turn. `claude_agent` adds it, Claude Code
/// keeps such a message in another form.
const MID_TURN: &str = "is_mid_turn";

/// The kinds of news that say nothing for the transcript. Any other one is a kind that this version
/// does not know.
const OTHER_NEWS: [&str; 34] = [
    "api_error",
    "api_retry",
    "away_summary",
    "background_tasks_changed",
    "bridge_status",
    "commands_changed",
    "compact_boundary",
    "control_request_progress",
    "elicitation_complete",
    "files_persisted",
    "hook_progress",
    "hook_response",
    "hook_started",
    "informational",
    "init",
    "memory_recall",
    "microcompact_boundary",
    "mirror_error",
    "model_refusal_fallback",
    "model_refusal_no_fallback",
    "notification",
    "permission_denied",
    "plugin_install",
    "session_state_changed",
    "session_writes_lost",
    "status",
    "stop_hook_summary",
    "task_notification",
    "task_progress",
    "task_started",
    "task_updated",
    "thinking_tokens",
    "turn_duration",
    "worker_shutting_down",
];

/// The kinds of messages that say nothing for the transcript and that `claude_agent` has no type for.
const OTHER_MESSAGES: [&str; 5] = [
    "active_goal",
    "auth_status",
    "command_lifecycle",
    "prompt_suggestion",
    "tool_use_summary",
];

/// The subagent that something is inside of, `None` is the conversation itself.
type Parent = Option<ItemId>;

/// Reads a conversation. Each method returns the ids of the items that are new, have changed or are
/// gone, an item inside of a subagent as the subagent. Nothing means that there is nothing to draw.
#[derive(Debug, Default)]
pub struct Reader {
    items: Items,
    turn: Option<Turn>,
    /// The message that each one writes now, a subagent and the main Claude.
    writers: HashMap<Parent, Writer>,
    /// Which items each message of Claude has made, by the id of the message.
    sources: HashMap<String, Vec<ItemId>>,
    /// The items the message that is being read has made.
    made: Vec<ItemId>,
    /// The files as the tools have left them.
    latest: Latest,
    /// What the conversation has cost so far, Claude says only the sum.
    cost_usd: f64,
    /// The unknown kinds that a warning was already written about.
    unknown: HashSet<String>,
}

/// One message of the API. It comes in pieces, then each of its blocks whole, and both have to give
/// the same item, so the texts and the thoughts in it are counted.
#[derive(Debug, Default)]
struct Writer {
    message: String,
    /// The items of the blocks that come in pieces, by the index of the block.
    pieces: HashMap<u64, ItemId>,
    streamed: Counts,
    whole: Counts,
}

#[derive(Debug, Default)]
struct Counts {
    texts: usize,
    thoughts: usize,
}

#[derive(Clone, Copy)]
enum Voice {
    Says,
    Thinks,
}

impl Counts {
    /// The id of the next block of the kind in the message.
    fn next(&mut self, message: &str, voice: Voice) -> ItemId {
        let (count, name) = match voice {
            Voice::Says => (&mut self.texts, "text"),
            Voice::Thinks => (&mut self.thoughts, "thinking"),
        };
        let id = ItemId::new(format!("{message}/{name}-{count}"));
        *count += 1;
        id
    }
}

impl Voice {
    fn content(self, text: &str) -> ItemContent {
        match self {
            Self::Says => ItemContent::Assistant(text.to_string()),
            Self::Thinks => ItemContent::Thinking(text.to_string()),
        }
    }
}

impl Reader {
    /// A whole stored conversation, from `conversations().messages`. A live one can go on from it.
    pub fn stored<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Self {
        let mut reader = Self::default();
        for message in messages {
            reader.read(message);
        }
        reader.close_turn(None, None);
        reader.items.take_changed();
        reader
    }

    /// The oldest first. Copying them is cheap, the texts are shared.
    #[must_use]
    pub fn items(&self) -> &[Arc<Item>] {
        self.items.list()
    }

    /// A message the user has just sent, `id` is what `Session::send` returned. A live conversation
    /// does not repeat what it was told, so without this the message would be missing.
    pub fn sent(&mut self, id: &str, text: &str, time: SystemTime) -> Vec<ItemId> {
        self.hear(&None, id, text, Some(time));
        self.items.take_changed()
    }

    /// A message of the user that Claude has just read in the middle of its turn, which goes on.
    pub fn taken_in(
        &mut self,
        id: &str,
        text: &str,
        time: SystemTime,
    ) -> Vec<ItemId> {
        self.take_in(id, text, Some(time));
        self.items.take_changed()
    }

    /// The message `id` was not taken by Claude after all, so it is not a part of the conversation.
    pub fn take_back(&mut self, id: &str) {
        let id = ItemId::new(id);
        self.items.remove(&id);
        if self.turn.as_ref().is_some_and(|turn| turn.first == id) {
            self.turn = None;
        }
    }

    /// How the last turn has ended, `None` when none has.
    #[must_use]
    pub fn outcome(&self) -> Option<Outcome> {
        let mut items = self.items.list().iter().rev();
        items.find_map(|item| match &item.content {
            ItemContent::TurnEnd(end) => Some(end.outcome),
            _ => None,
        })
    }

    /// The last text of Claude in the last turn.
    #[must_use]
    pub fn last_answer(&self) -> Option<&str> {
        let items = self.items.list().iter().rev();
        let mut said =
            items.take_while(|it| !matches!(it.content, ItemContent::User(_)));
        said.find_map(|item| match &item.content {
            ItemContent::Assistant(text) => Some(text.as_str()),
            _ => None,
        })
    }

    /// The next message of the conversation.
    pub fn read(&mut self, message: &Message) -> Vec<ItemId> {
        match message {
            Message::Assistant(message) => self.assistant(message),
            Message::User(message) => self.user(message),
            Message::Stream(piece) => self.stream(piece),
            Message::Result(result) => self.end_turn(result),
            Message::System(news) => self.news(news),
            // The limits have a place of their own in the window.
            Message::RateLimit(_) => {}
            Message::Other(message) => self.other(message),
        }
        self.items.take_changed()
    }

    /// What a subagent said, from `conversations().subagent_messages`: a stored conversation does not
    /// have it inside. It belongs to the first empty subagent that was given the same task.
    pub fn read_subagent(&mut self, messages: &[Message]) -> Vec<ItemId> {
        let Some(parent) = self.place_of_subagent(messages) else {
            tracing::warn!("the conversation does not have the call of a subagent");
            return Vec::new();
        };
        for message in messages {
            let mut message = message.clone();
            match &mut message {
                Message::Assistant(it) => {
                    it.parent_tool_use_id = Some(parent.to_string());
                }
                Message::User(it) => {
                    it.parent_tool_use_id = Some(parent.to_string());
                }
                _ => continue,
            }
            match &message {
                Message::Assistant(it) => self.assistant(it),
                Message::User(it) => self.user(it),
                _ => {}
            }
        }
        self.items.stop_inside(&parent);
        self.items.take_changed()
    }

    /// The call that the subagent with these messages was started by. One inside of another is known only
    /// after that one was read.
    #[must_use]
    pub fn place_of_subagent(&self, messages: &[Message]) -> Option<ItemId> {
        let prompt = messages.iter().find_map(|message| match message {
            Message::User(user) => Some(user.message.content.text()),
            _ => None,
        });
        self.items.empty_subagent(&prompt?)
    }

    /// The conversation is over, with a reason when that was not on purpose. What still ran does not
    /// any more.
    pub fn close(&mut self, error: Option<&str>) -> Vec<ItemId> {
        if let Some(error) = error {
            self.fail(&format!("closed-{}", self.items.list().len()), error, None);
        }
        self.close_turn(None, None);
        self.items.take_changed()
    }

    fn assistant(&mut self, message: &Assistant) {
        let time = time_of(&message.other);
        self.forget(&message.other);
        let Some(parent) = self.parent(message.parent_tool_use_id.as_deref()) else {
            return;
        };
        // The answer to a command of Claude Code, such as `/context`, is not from the model either.
        let is_command = command_of(&message.other).is_some();
        let is_own = message.message.model == SYNTHETIC && !is_command;
        if message.error.is_some() || is_own {
            let text = words::with_advice(message.text(), message.error.as_deref());
            match text.trim() {
                "" | NO_ANSWER => {}
                _ if parent.is_some() => {
                    let id = ItemId::new(&message.uuid);
                    self.put(&parent, id, time, ItemContent::Error(text));
                }
                _ => self.fail(&message.uuid, &text, time),
            }
            return;
        }

        self.made.clear();
        for block in &message.message.content {
            match block {
                Block::Text { text, .. } => {
                    self.write(&parent, message, Voice::Says, text, time);
                }
                Block::Thinking { thinking, .. } => {
                    self.write(&parent, message, Voice::Thinks, thinking, time);
                }
                Block::ToolUse {
                    id, name, input, ..
                } => self.call(&parent, id, name, input, time),
                // A tool result is only in a message to Claude.
                Block::ToolResult { .. } => {}
                Block::Other(block) => self.other_block(&parent, block, time),
            }
        }
        let made = std::mem::take(&mut self.made);
        self.sources.insert(message.uuid.clone(), made);
    }

    /// A whole text or thought. When it came in pieces before, it takes their place.
    fn write(
        &mut self,
        parent: &Parent,
        message: &Assistant,
        voice: Voice,
        text: &str,
        time: Option<SystemTime>,
    ) {
        // Thoughts can be kept secret and are empty then.
        if text.is_empty() {
            return;
        }
        // Every message of the API has an id, but what has none must not join into one item.
        let id = match message.message.id.as_str() {
            "" => &message.uuid,
            id => id,
        };
        let writer = self.writer(parent, id);
        let id = writer.whole.next(&writer.message, voice);
        if text.trim().is_empty() {
            self.items.remove(&id);
        } else {
            self.put(parent, id, time, voice.content(text));
        }
    }

    fn stream(&mut self, piece: &StreamEvent) {
        let Some(parent) = self.parent(piece.parent_tool_use_id.as_deref()) else {
            return;
        };
        let event = &piece.event;
        let index = event["index"].as_u64().unwrap_or_default();
        match event["type"].as_str().unwrap_or_default() {
            "message_start" => {
                let id = event["message"]["id"].as_str().unwrap_or_default();
                self.writer(&parent, id);
            }
            // The name of a tool is known before what it is called with.
            "content_block_start" => {
                let block = &event["content_block"];
                if let (Some(id), Some(name)) = names_of_call(block) {
                    self.call(&parent, id, name, &Value::Null, None);
                }
            }
            "content_block_delta" => {
                let (voice, text) = match (piece.text(), piece.thinking()) {
                    (Some(text), _) => (Voice::Says, text),
                    (None, Some(text)) => (Voice::Thinks, text),
                    // Parameters of a tool, a signature, a citation: they come whole later.
                    (None, None) => return,
                };
                self.append(&parent, index, voice, text);
            }
            "content_block_stop" | "message_delta" | "message_stop" | "ping" => {}
            kind => self.not_known(&format!("stream event {kind}"), event),
        }
    }

    fn append(&mut self, parent: &Parent, index: u64, voice: Voice, text: &str) {
        if text.is_empty() {
            return;
        }
        let writer = self.writers.entry(parent.clone()).or_default();
        let id = if let Some(id) = writer.pieces.get(&index) {
            id.clone()
        } else {
            let id = writer.streamed.next(&writer.message, voice);
            writer.pieces.insert(index, id.clone());
            id
        };
        let is_known = self.items.edit(&id, |item| match &mut item.content {
            ItemContent::Assistant(all) | ItemContent::Thinking(all) => {
                all.push_str(text);
            }
            _ => {}
        });
        if !is_known {
            self.put(parent, id, None, voice.content(text));
        }
    }

    fn user(&mut self, message: &User) {
        let time = time_of(&message.other);
        let Some(parent) = self.parent(message.parent_tool_use_id.as_deref()) else {
            return;
        };
        let blocks = match &message.message.content {
            Content::Text(text) => {
                vec![Block::Text {
                    text: text.clone(),
                    other: Map::new(),
                }]
            }
            Content::Blocks(blocks) => blocks.clone(),
        };
        // The data are those of a single result.
        let is_result = |it: &&Block| matches!(it, Block::ToolResult { .. });
        let is_single = blocks.iter().filter(is_result).count() == 1;
        let data = message.tool_use_result.as_ref().filter(|_| is_single);
        let mut said = Vec::new();
        for block in &blocks {
            match block {
                Block::ToolResult {
                    tool_use_id,
                    content,
                    is_error,
                    ..
                } => self.finish(
                    tool_use_id,
                    &tool::text_of(content),
                    is_error.unwrap_or_default(),
                    data,
                    time,
                ),
                Block::Text { text, .. } => said.push(text.clone()),
                Block::Other(block) => said.push(words::placeholder(block)),
                Block::Thinking { .. } | Block::ToolUse { .. } => {}
            }
        }
        if !said.is_empty() && !is_for_claude(message) {
            let id = message.uuid.as_deref().unwrap_or_default();
            let text = said.join("\n");
            if message.other.get(MID_TURN) == Some(&Value::Bool(true)) {
                self.take_in(id, &text, time);
            } else {
                self.hear(&parent, id, &text, time);
            }
        }
    }

    /// A message that the turn has taken in, so it does not begin another one.
    fn take_in(&mut self, id: &str, text: &str, time: Option<SystemTime>) {
        let id = ItemId::new(id);
        if self.items.get(&id).is_none() {
            self.put(&None, id, time, ItemContent::User(text.to_string()));
        }
    }

    /// Something in the voice of the user. Claude Code writes under it too.
    fn hear(
        &mut self,
        parent: &Parent,
        id: &str,
        text: &str,
        time: Option<SystemTime>,
    ) {
        let id = ItemId::new(id);
        // What was sent from here can come back.
        if self.items.get(&id).is_some() {
            return;
        }
        match words::meaning(text) {
            Words::Prompt(text) => {
                match parent {
                    // The task of a subagent is a part of its item.
                    Some(parent) if self.is_task_of(parent, &text) => return,
                    Some(_) => {}
                    None => self.close_turn(None, None),
                }
                self.put(parent, id, time, ItemContent::User(text));
            }
            Words::Output(text) => {
                self.put(parent, id, time, ItemContent::Assistant(text));
            }
            Words::Stopped if parent.is_none() => self.stop(id, time),
            Words::Stopped => self.put(parent, id, time, ItemContent::Stopped),
            Words::Nothing => {}
        }
    }

    fn news(&mut self, news: &System) {
        match news.subtype.as_str() {
            "local_command" | "local_command_output" => {
                let text = news.other.get("content").and_then(Value::as_str);
                let id = news.other.get("uuid").and_then(Value::as_str);
                if let (Some(text), Some(id)) = (text, id) {
                    let text = words::output_of_command(text);
                    if !text.is_empty() {
                        self.put(
                            &None,
                            ItemId::new(id),
                            time_of(&news.other),
                            ItemContent::Assistant(text.to_string()),
                        );
                    }
                }
            }
            kind if OTHER_NEWS.contains(&kind) => {}
            kind => {
                let kind = format!("news {kind}");
                self.not_known(&kind, &Value::Object(news.other.clone()));
            }
        }
    }

    fn other(&mut self, message: &Value) {
        match message["type"].as_str().unwrap_or_default() {
            "tool_progress" => {
                let id = message["tool_use_id"].as_str().unwrap_or_default();
                let seconds = message["elapsed_time_seconds"].as_f64();
                let elapsed =
                    seconds.and_then(|it| Duration::try_from_secs_f64(it).ok());
                self.items.edit(&ItemId::new(id), |item| {
                    if let ItemContent::Tool(tool) = &mut item.content
                        && tool.state == ToolState::Running
                    {
                        tool.elapsed = elapsed.or(tool.elapsed);
                    }
                });
            }
            // Such as after `/clear`: another conversation begins in the same session.
            "conversation_reset" => {
                self.items.clear();
                self.turn = None;
                self.writers.clear();
                self.sources.clear();
            }
            kind if OTHER_MESSAGES.contains(&kind) => {}
            kind => self.not_known(&format!("message {kind}"), message),
        }
    }

    /// A block `claude_agent` has no type for: a tool that runs at the API, or something new.
    fn other_block(
        &mut self,
        parent: &Parent,
        block: &Value,
        time: Option<SystemTime>,
    ) {
        let kind = block["type"].as_str().unwrap_or_default();
        if let (Some(id), Some(name)) = names_of_call(block) {
            self.call(parent, id, name, &block["input"], time);
        } else if kind.ends_with("_tool_result") {
            let id = block["tool_use_id"].as_str().unwrap_or_default();
            let content = &block["content"];
            let is_error = content["error_code"].is_string();
            let text = tool::text_of_value(content);
            self.finish(id, &text, is_error, None, time);
        } else if kind != "redacted_thinking" && kind != "fallback" {
            self.not_known(&format!("block {kind}"), block);
        }
    }

    fn call(
        &mut self,
        parent: &Parent,
        id: &str,
        name: &str,
        input: &Value,
        time: Option<SystemTime>,
    ) {
        let id = ItemId::new(id);
        let fresh = tool::called(name, input);
        // Its result can come sooner than the whole of the call.
        let is_known = self.items.edit(&id, |item| {
            item.time = item.time.or(time);
            match (&mut item.content, &fresh) {
                (ItemContent::Tool(tool), ItemContent::Tool(fresh)) => {
                    tool.subject.clone_from(&fresh.subject);
                    tool.input.clone_from(&fresh.input);
                }
                (ItemContent::Subagent(agent), ItemContent::Subagent(fresh)) => {
                    agent.name.clone_from(&fresh.name);
                    agent.task.clone_from(&fresh.task);
                    agent.prompt.clone_from(&fresh.prompt);
                }
                _ => {}
            }
        });
        if !is_known {
            self.put(parent, id, time, fresh);
        }
    }

    fn finish(
        &mut self,
        id: &str,
        text: &str,
        is_error: bool,
        data: Option<&Value>,
        time: Option<SystemTime>,
    ) {
        let id = ItemId::new(id);
        let mut edit = match self.items.get(&id).map(|item| &item.content) {
            Some(ItemContent::Tool(tool)) if !is_error => {
                edits::done(&tool.name, &tool.subject, data)
            }
            _ => None,
        };
        if let Some(edit) = &mut edit {
            self.latest.share(edit);
        }
        let has_edit = edit.is_some();
        let is_known = self.items.edit(&id, |item| {
            let began = item.time;
            let state = match is_error {
                true if words::is_interruption(text) => ToolState::Stopped,
                true => ToolState::Failed,
                false => ToolState::Done,
            };
            match &mut item.content {
                ItemContent::Tool(tool) => {
                    let ran = began
                        .zip(time)
                        .and_then(|(began, time)| time.duration_since(began).ok());
                    tool.elapsed = ran.or(tool.elapsed);
                    tool.state = state;
                    let (output, language) = tool::output(tool, text);
                    tool.output = Some(output);
                    tool.language = language;
                    tool.edit = edit;
                }
                ItemContent::Subagent(agent) => {
                    agent.state = state;
                    agent.report = Some(text.to_string());
                }
                _ => {}
            }
        });
        if !is_known {
            tracing::warn!(%id, "the result of a tool has no call");
        }
        if has_edit {
            self.tell_end(&id);
        }
    }

    /// The turn of the item has ended already and there is another edit in it: a subagent works in the
    /// background, or it was read after the conversation.
    fn tell_end(&mut self, id: &ItemId) {
        let is_end =
            |item: &Arc<Item>| matches!(item.content, ItemContent::TurnEnd(_));
        let list = self.items.list();
        let Some(index) = self.items.index(id) else {
            return;
        };
        let Some(end) = list[index..].iter().position(is_end) else {
            return;
        };
        let end = index + end;
        let start = list[..index].iter().rposition(is_end);
        let start = start.map_or(0, |before| before + 1);
        let ItemContent::TurnEnd(known) = &list[end].content else {
            return;
        };
        let edits = edits::of_turn(&list[start..end], &known.edits);
        if edits != known.edits {
            let end = list[end].id.clone();
            self.items.edit(&end, |item| {
                if let ItemContent::TurnEnd(end) = &mut item.content {
                    end.edits = edits;
                }
            });
        }
    }

    /// The writer of the message with this id, a new one when another message begins.
    fn writer(&mut self, parent: &Parent, message: &str) -> &mut Writer {
        let writer = self.writers.entry(parent.clone()).or_default();
        if writer.message != message {
            *writer = Writer {
                message: message.to_string(),
                ..Writer::default()
            };
        }
        writer
    }

    /// Whose message it is. `None` when it belongs to a call that is not here, then there is no place
    /// for it.
    fn parent(&mut self, call: Option<&str>) -> Option<Parent> {
        let Some(call) = call else {
            return Some(None);
        };
        let id = ItemId::new(call);
        let agent = match self.items.get(&id).map(|item| &item.content) {
            Some(ItemContent::Subagent(_)) => return Some(Some(id)),
            // Another tool than the one for subagents can have one inside, such as a skill.
            Some(ItemContent::Tool(tool)) => agent_of(tool),
            _ => {
                tracing::warn!(call, "a message of a subagent has no call");
                return None;
            }
        };
        self.items.edit(&id, |item| {
            item.content = ItemContent::Subagent(agent);
        });
        Some(Some(id))
    }

    /// Adds an item or replaces the one with this id.
    fn put(
        &mut self,
        parent: &Parent,
        id: ItemId,
        time: Option<SystemTime>,
        content: ItemContent,
    ) {
        if parent.is_none() {
            let turn = self.turn.get_or_insert_with(|| Turn::new(id.clone()));
            turn.time = time.or(turn.time);
        }
        self.made.push(id.clone());
        let item = Item { id, time, content };
        self.items.put(parent.as_ref(), item);
    }

    fn is_task_of(&self, agent: &ItemId, text: &str) -> bool {
        matches!(
            self.items.get(agent).map(|item| &item.content),
            Some(ItemContent::Subagent(agent)) if agent.prompt.trim() == text.trim()
        )
    }

    /// There is no answer, `id` is for the item that says why.
    fn fail(&mut self, id: &str, text: &str, time: Option<SystemTime>) {
        let content = ItemContent::Error(text.trim().to_string());
        self.put(&None, ItemId::new(id), time, content);
        if let Some(turn) = &mut self.turn {
            turn.has_failed = true;
        }
    }

    fn stop(&mut self, id: ItemId, time: Option<SystemTime>) {
        self.put(&None, id, time, ItemContent::Stopped);
        if let Some(turn) = &mut self.turn {
            turn.is_stopped = true;
        }
    }

    fn end_turn(&mut self, result: &TurnResult) {
        let elapsed = Duration::try_from_secs_f64(result.duration_ms / 1000.0).ok();
        let cost_usd = Some(self.cost_since_last(result.total_cost_usd));
        let text = |name: &str| result.other.get(name).and_then(Value::as_str);

        // The user can send another message before the turn ends, then it is closed here already.
        if let Some(asked) = text("user_message_uuid") {
            let is_known = self.items.edit(&turn::end_of(asked), |item| {
                if let ItemContent::TurnEnd(end) = &mut item.content {
                    (end.elapsed, end.cost_usd) = (elapsed, cost_usd);
                }
            });
            if is_known {
                return;
            }
        }
        let is_told = self
            .turn
            .as_ref()
            .is_some_and(|turn| turn.is_stopped || turn.has_failed);
        if result.is_error && !is_told {
            let id = text("uuid").unwrap_or("result").to_string();
            if turn::was_aborted(result) {
                self.stop(ItemId::new(id), None);
            } else {
                self.fail(&id, &turn::reason(result), None);
            }
        }
        self.close_turn(elapsed, cost_usd);
    }

    /// The sum begins again when the session does, and a turn that has not begun says zero.
    fn cost_since_last(&mut self, sum: f64) -> f64 {
        if sum == 0.0 {
            return 0.0;
        }
        let before = std::mem::replace(&mut self.cost_usd, sum);
        if sum >= before { sum - before } else { sum }
    }

    fn close_turn(&mut self, elapsed: Option<Duration>, cost_usd: Option<f64>) {
        let Some(turn) = self.turn.take() else {
            return;
        };
        self.items.stop_from(&turn.first);
        let first = self.items.index(&turn.first);
        let items = &self.items.list()[first.unwrap_or(self.items.list().len())..];
        let end = TurnEnd {
            outcome: turn.outcome(),
            elapsed,
            cost_usd,
            edits: edits::of_turn(items, &[]),
        };
        let item = Item {
            id: turn::end_of(turn.first.as_str()),
            time: turn.time,
            content: ItemContent::TurnEnd(end),
        };
        self.items.put(None, item);
    }

    /// Takes away what the message says that it replaces, for example an answer that was refused in the
    /// middle.
    fn forget(&mut self, fields: &Map<String, Value>) {
        let replaced = fields.get("supersedes").and_then(Value::as_array);
        for uuid in replaced.into_iter().flatten().filter_map(Value::as_str) {
            for id in self.sources.remove(uuid).unwrap_or_default() {
                self.items.remove(&id);
            }
        }
    }

    /// Each kind is a warning only once, or a long conversation would fill the journal with it.
    fn not_known(&mut self, kind: &str, message: &Value) {
        if self.unknown.insert(kind.to_string()) {
            // The kind is in the message, the journal joins those that have the same one.
            tracing::warn!("Claude says what this version does not know: {kind}");
        }
        tracing::debug!(kind, %message, "not in the transcript");
    }
}

/// The id and the name of a call, also of a tool that runs at the API: `server_tool_use`,
/// `mcp_tool_use`.
fn names_of_call(block: &Value) -> (Option<&str>, Option<&str>) {
    match block["type"].as_str() {
        Some(kind) if kind.ends_with("tool_use") => {
            (block["id"].as_str(), block["name"].as_str())
        }
        _ => (None, None),
    }
}

fn agent_of(tool: &ToolUse) -> Subagent {
    Subagent {
        name: tool.name.clone(),
        task: tool.subject.clone(),
        prompt: tool.input.clone(),
        state: tool.state,
        report: tool.output.clone(),
        items: Vec::new(),
    }
}

/// What Claude Code has told Claude by itself. The live form and the stored one name it differently.
fn is_for_claude(message: &User) -> bool {
    let is = |name: &str| message.other.get(name) == Some(&Value::Bool(true));
    let origin = message
        .other
        .get("origin")
        .and_then(|it| it["kind"].as_str());
    message.is_compact_summary
        || is("isMeta")
        || is("is_meta")
        || is("isSynthetic")
        || origin == Some("task-notification")
        // The user has chosen the model by a button, which is not a part of the conversation.
        || (is("isReplay") && command_of(&message.other) == Some("model"))
}

/// The name of the command of Claude Code that the message is an answer to.
fn command_of(fields: &Map<String, Value>) -> Option<&str> {
    fields.get("local_command_run")?["command"].as_str()
}

fn time_of(fields: &Map<String, Value>) -> Option<SystemTime> {
    let text = fields.get("timestamp")?.as_str()?;
    let time = text
        .parse::<jiff::Timestamp>()
        .and_then(SystemTime::try_from);
    match time {
        Ok(time) => Some(time),
        Err(error) => {
            tracing::debug!(%error, text, "the time of a message cannot be read");
            None
        }
    }
}
