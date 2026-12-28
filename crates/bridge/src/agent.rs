//! The service `agent`: threads of a coding agent. A thread is a session of Claude Code and has
//! its id.

use std::{collections::BTreeMap, path::PathBuf};

use crate::session::{
    ContentBlock, PermissionOption, PermissionOutcome, PromptResponse, SessionId,
    SessionUpdate, ToolCallId, ToolCallUpdate,
};
use serde::{Deserialize, Serialize};

use crate::method::{Done, methods};

methods! {
    "agent/threads": Threads => ThreadList,
    "agent/new": New => Opened,
    "agent/load": Load => Opened,
    "agent/prompt": Prompt => PromptResponse,
    "agent/cancel": Cancel => Done,
    "agent/configure": Configure => Configured,
    "agent/rewind": Rewind => Rewound,
    "agent/stopTask": StopTask => Done,
    "agent/close": Close => Done,
    "agent/rename": Rename => Done,
    "agent/archive": Archive => Done,
    "agent/profiles": Profiles => ProfileList,
    "agent/usage": Usage => UsageWindows,
    "agent/permission": Permission => PermissionOutcome,
    "agent/question": Question => QuestionOutcome,
}

/// Asks for the threads of a project, the newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Threads {
    pub cwd: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadList {
    pub threads: Vec<Thread>,
    /// The cursor of the threads after these.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub id: SessionId,
    pub title: String,
    pub cwd: PathBuf,
    pub updated_at: String,
    pub status: ThreadStatus,
    /// The id of the [`Profile`] it belongs to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThreadStatus {
    Idle,
    Working,
    /// Waits for the user.
    Waiting,
    Failed,
}

/// Starts a thread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct New {
    pub cwd: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

/// Goes on with a thread. Its history arrives as [`Update`]s before the answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Load {
    pub cwd: PathBuf,
    pub thread: SessionId,
    /// `false` only reads the history: the agent of the thread is started by the first
    /// [`Prompt`] or [`Configure`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<bool>,
}

/// A thread that can be talked to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Opened {
    pub thread: SessionId,
    /// Not there when the agent of the thread was not started, so they are not known. Then
    /// [`OptionsChanged`] tells them once it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Options>,
}

/// What a thread runs with and what it could.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Options {
    pub models: Vec<Choice>,
    pub model: String,
    /// Empty for a model that has no efforts; `effort` is not there then.
    pub efforts: Vec<Choice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub modes: Vec<Choice>,
    pub mode: String,
    pub commands: Vec<SlashCommand>,
}

/// A model, an effort or a mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlashCommand {
    /// Without the slash.
    pub name: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub argument_hint: Option<String>,
}

/// Sends a message. It is answered when the turn ends, and refused with error `-32002`
/// while another one runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prompt {
    pub thread: SessionId,
    pub content: Vec<ContentBlock>,
}

/// Stops the turn that runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cancel {
    pub thread: SessionId,
}

/// Changes what a thread runs with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Configure {
    pub thread: SessionId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Configured {
    pub options: Options,
}

/// Forgets the messages from `message` on. The files stay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rewind {
    pub thread: SessionId,
    /// `_meta.messageId` of a user message.
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rewound {
    /// The thread to go on with; it may be a new one.
    pub thread: SessionId,
}

/// Stops a background command or a subagent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StopTask {
    pub thread: SessionId,
    pub task: String,
}

/// Ends the process of a thread. The history stays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Close {
    pub thread: SessionId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rename {
    pub cwd: PathBuf,
    pub thread: SessionId,
    pub title: String,
}

/// Takes a thread off the list. The history stays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Archive {
    pub cwd: PathBuf,
    pub thread: SessionId,
}

/// Asks for the profiles a thread can be started with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profiles {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileList {
    pub profiles: Vec<Profile>,
    pub default: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
}

/// Asks how much of the limits of the account is used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageWindows {
    /// Empty for an API key.
    pub windows: Vec<UsageWindow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    /// Such as `five_hour`, `seven_day`, or `monthly_cap`, which limits what is spent and has
    /// `used`, `limit` and `currency`.
    pub kind: String,
    pub used_percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub used: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
}

/// The bridge asks whether a tool may run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Permission {
    pub thread: SessionId,
    pub tool_call: ToolCallUpdate,
    pub options: Vec<PermissionOption>,
    /// The tool call of the subagent that asks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<ToolCallId>,
}

/// The bridge asks the user what the agent wants to know.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Question {
    pub thread: SessionId,
    pub questions: Vec<QuestionItem>,
    /// The tool call of the subagent that asks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<ToolCallId>,
}

/// A question as the tool `AskUserQuestion` gets it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionItem {
    pub question: String,
    /// A word or two for a narrow place.
    #[serde(default)]
    pub header: String,
    #[serde(default)]
    pub multi_select: bool,
    pub options: Vec<Answer>,
}

/// An answer to choose from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub label: String,
    #[serde(default)]
    pub description: String,
    /// What choosing it leads to, as Markdown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum QuestionOutcome {
    /// The labels of the answers by the texts of the questions.
    Answered {
        answers: BTreeMap<String, String>,
    },
    NotAnswered {
        outcome: Cancelled,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Cancelled {
    Cancelled,
}

/// A thread said or did something.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Update {
    pub thread: SessionId,
    pub update: SessionUpdate,
    /// The tool call of the subagent it comes from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<ToolCallId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusChanged {
    pub thread: SessionId,
    pub cwd: PathBuf,
    pub status: ThreadStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OptionsChanged {
    pub thread: SessionId,
    pub options: Options,
}
