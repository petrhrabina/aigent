//! What Claude Code says about itself and its sessions.

use serde::Deserialize;
use serde_json::{Map, Value};

/// What Claude Code says about itself when a session opens.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct About {
    /// Commands the user can send as `/{name}`.
    pub commands: Vec<Command>,
    /// Models the user can choose.
    pub models: Vec<Model>,
    /// Subagents Claude can start.
    pub agents: Vec<Agent>,
    /// Who pays.
    pub account: Account,
    /// The other fields.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// A command the user can send as `/{name}`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Command {
    /// Without the slash.
    pub name: String,
    /// What it does.
    pub description: String,
    /// What can follow the name, for example `<file>`.
    pub argument_hint: String,
}

/// A model the user can choose.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Model {
    /// What [`Options::model`](crate::Options::model) and [`Session::set_model`](crate::Session::set_model) take.
    pub value: String,
    /// The name for the user.
    pub display_name: String,
    /// What it is good for.
    pub description: String,
    /// The efforts it knows, the names are those of [`Effort`](crate::Effort).
    pub supported_effort_levels: Vec<String>,
    /// Whether [`PermissionMode::Auto`](crate::PermissionMode::Auto) works with it.
    pub supports_auto_mode: bool,
    /// The full name that [`value`](Self::value) stands for. Claude Code does not know it for a model that
    /// is not among its own.
    pub resolved_model: Option<String>,
}

/// A subagent Claude can start.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Agent {
    /// The name.
    pub name: String,
    /// When Claude uses it.
    pub description: String,
    /// Its model, otherwise that of the conversation.
    pub model: Option<String>,
}

/// Who pays.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Account {
    /// The e-mail.
    pub email: Option<String>,
    /// The organization.
    pub organization: Option<String>,
    /// The plan.
    pub subscription_type: Option<String>,
}

/// How full the context is.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ContextUsage {
    /// The model it is counted for.
    pub model: String,
    /// Tokens in the context.
    pub total_tokens: u64,
    /// The most tokens it can have.
    pub max_tokens: u64,
    /// How much of it is used, 0 to 100.
    pub percentage: f64,
    /// What takes the space: `categories`, `memoryFiles`, `mcpTools`…
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// An MCP server of a session.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct McpServer {
    /// The name.
    pub name: String,
    /// `connected`, `failed`, `needs-auth`, `pending` or `disabled`.
    pub status: String,
    /// Why it failed.
    pub error: Option<String>,
    /// The other fields.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// What a return of files changed.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Rewind {
    /// Whether it is possible.
    pub can_rewind: bool,
    /// Why not.
    pub error: Option<String>,
    /// The files.
    pub files_changed: Vec<String>,
    /// Lines added.
    pub insertions: u64,
    /// Lines removed.
    pub deletions: u64,
}

/// How much of the limits of the account is used.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// Five hours.
    pub five_hour: Option<Window>,
    /// Seven days, all models together.
    pub seven_day: Option<Window>,
    /// Seven days of single models.
    pub model_scoped: Vec<ModelWindow>,
    /// The other windows and credits.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// A limit of the account.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Window {
    /// How much is used, 0 to 100.
    pub utilization: Option<f64>,
    /// When it starts again, in ISO 8601.
    pub resets_at: Option<String>,
}

/// A limit of one model.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ModelWindow {
    /// The name of the model for the user.
    pub display_name: String,
    /// How much is used, 0 to 100.
    pub utilization: Option<f64>,
    /// When it starts again, in ISO 8601.
    pub resets_at: Option<String>,
}

/// The end of what a command has written so far.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(default)]
pub struct TaskOutput {
    /// The last 8 KiB.
    pub output: String,
    /// The size of all of it.
    pub total_bytes: u64,
    /// Whether the beginning is missing here.
    pub truncated: bool,
}
