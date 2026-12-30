use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use git::LineCounts;

/// Of an item. Claude Code gives it, or it is made of the id of a message.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ItemId(String);

impl ItemId {
    /// The id with this text.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// Its text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ItemId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// One thing in a conversation. Whoever changes an item makes a new `Arc` of it, so a reader finds
/// the changed ones by comparing the pointers.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Is the same for the whole life of the item, also when the conversation is read again.
    pub id: ItemId,
    /// When it was finished, or when a tool began. `None` while Claude is still writing it.
    pub time: Option<SystemTime>,
    /// What it is.
    pub content: ItemContent,
}

/// What was said or done.
#[derive(Clone, Debug, PartialEq)]
pub enum ItemContent {
    /// A message of the user, a plain text.
    User(String),
    /// An answer of Claude in Markdown.
    Assistant(String),
    /// What Claude thought before the answer, in Markdown.
    Thinking(String),
    /// Claude has called a tool.
    Tool(ToolUse),
    /// Claude has given a task to another one.
    Subagent(Subagent),
    /// Claude has ended with a message of the user.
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
    /// How far it is.
    pub state: ToolState,
    /// `None` until the tool ends.
    pub output: Option<String>,
    /// The language of the output for its highlighting, or the extension of its file.
    pub language: String,
    /// How long it ran, or how long it has been running, as far as it is known.
    pub elapsed: Option<Duration>,
    /// What it has changed in a file, when it is a tool for that and has done so.
    pub edit: Option<FileEdit>,
}

/// How a call of a tool, or a whole turn, has changed one file.
#[derive(Clone, Debug, PartialEq)]
pub struct FileEdit {
    /// As Claude called it, mostly from the root of the disk.
    pub path: PathBuf,
    /// The file was not there before.
    pub is_new: bool,
    /// `None` where it is not known.
    pub lines: Option<LineCounts>,
    /// `None` where the conversation does not have them, such as those of a large file. Then there is no
    /// diff to show.
    pub texts: Option<EditTexts>,
}

/// The whole text of a file before an edit and after it.
#[derive(Clone, Debug, PartialEq)]
pub struct EditTexts {
    /// Empty when there was no file.
    pub before: Arc<str>,
    /// As the edit has left it.
    pub after: Arc<str>,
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
    /// How far it is.
    pub state: ToolState,
    /// What it said in the end to the one who asked. `None` until then.
    pub report: Option<String>,
    /// What it said and did meanwhile, also other subagents.
    pub items: Vec<Arc<Item>>,
}

/// How far a tool or a subagent is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolState {
    /// It runs, waits for a permission, or Claude is still writing what to call it with.
    Running,
    /// It has ended.
    Done,
    /// It ended with an error, or was not allowed.
    Failed,
    /// The turn ended before the tool did.
    Stopped,
}

/// The end of what Claude did for one message of the user. A stored conversation does not have the
/// numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnEnd {
    /// How it has ended.
    pub outcome: Outcome,
    /// How long it took.
    pub elapsed: Option<Duration>,
    /// By the prices of the API.
    pub cost_usd: Option<f64>,
    /// What the tools for it have changed since the turn began, also those of subagents, each file once.
    /// The conversation does not say which files a command has changed, so those are not here.
    pub edits: Vec<FileEdit>,
}

/// How a turn has ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Claude has said all it wanted.
    Done,
    /// The user stopped it, an item `Stopped` is before it.
    Stopped,
    /// An item `Error` before it says why.
    Failed,
}
