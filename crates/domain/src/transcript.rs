//! What was said and done in a conversation, as the items that the window shows one below another.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::ItemId;

/// One thing in a conversation. Whoever changes an item makes a new `Arc` of it, so a reader finds
/// the changed ones by comparing the pointers.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Is the same for the whole life of the item, also when the conversation is read again.
    pub id: ItemId,
    /// When it was finished, or when a tool began. `None` while Claude is still writing it.
    pub time: Option<SystemTime>,
    pub content: ItemContent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ItemContent {
    /// A message of the user, a plain text.
    User(String),
    /// An answer of Claude in Markdown.
    Assistant(String),
    /// What Claude thought before the answer, in Markdown.
    Thinking(String),
    Tool(ToolUse),
    Subagent(Subagent),
    TurnEnd(TurnEnd),
    /// Why there is no answer.
    Error(String),
    /// The user stopped the answer.
    Stopped,
}

/// A call of a tool.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolUse {
    /// As Claude knows it, such as `Bash` or `mcp__host__read_ticket`.
    pub name: String,
    /// What it does it to, for one row: a command, a file, a pattern.
    pub subject: String,
    /// All that it was called with.
    pub input: String,
    pub state: ToolState,
    /// `None` until the tool ends.
    pub output: Option<String>,
    /// The language of the output for its highlighting, or the extension of its file.
    pub language: String,
    /// How long it ran, or how long it has been running, as far as it is known.
    pub elapsed: Option<Duration>,
}

/// Another Claude that this one has given a task to.
#[derive(Clone, Debug, PartialEq)]
pub struct Subagent {
    /// What kind it is, such as `Explore`.
    pub name: String,
    /// The task in a few words.
    pub task: String,
    /// The whole task.
    pub prompt: String,
    pub state: ToolState,
    /// What it said in the end to the one who asked. `None` until then.
    pub report: Option<String>,
    /// What it said and did meanwhile, also other subagents.
    pub items: Vec<Arc<Item>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolState {
    /// It runs, waits for a permission, or Claude is still writing what to call it with.
    Running,
    Done,
    /// It ended with an error, or was not allowed.
    Failed,
    /// The turn ended before the tool did.
    Stopped,
}

/// The end of what Claude did for one message of the user. A stored conversation does not have the
/// numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurnEnd {
    pub outcome: Outcome,
    pub elapsed: Option<Duration>,
    /// By the prices of the API.
    pub cost_usd: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// The user stopped it, an item `Stopped` is before it.
    Stopped,
    /// An item `Error` before it says why.
    Failed,
}
