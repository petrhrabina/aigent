//! What a thread says and asks. The messages have the shape of the Agent Client Protocol,
//! version 1, of which here is what the Agent panel reads.

use std::{fmt, path::PathBuf};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::wire::{lenient, string_enum, string_id, tagged_enum};

string_id!(
    /// Identifier of a conversation session, chosen by the agent.
    SessionId
);

string_id!(
    /// Identifier of a tool call inside a session, chosen by the agent.
    ToolCallId
);

string_id!(
    /// Identifier of one choice of a permission request.
    PermissionOptionId
);

string_enum!(
    /// Why a prompt turn ended.
    StopReason {
        /// The agent finished its answer.
        EndTurn = "end_turn",
        /// The model ran out of output tokens.
        MaxTokens = "max_tokens",
        /// The turn used up its allowed number of model requests.
        MaxTurnRequests = "max_turn_requests",
        /// The model refused to continue.
        Refusal = "refusal",
        /// The client cancelled the turn.
        Cancelled = "cancelled",
    }
);

/// Result of `session/prompt`: the end of a turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptResponse {
    /// Why the turn ended.
    pub stop_reason: StopReason,
    /// Token usage of the turn as a raw protocol object, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Value>,
}

/// A piece of text.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextContent {
    /// The text (Markdown in agent messages).
    pub text: String,
}

/// An image.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaContent {
    /// Base64 encoded bytes.
    pub data: String,
    /// MIME type of the data.
    #[serde(default)]
    pub mime_type: String,
}

/// A reference to a resource the agent can read itself.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceLink {
    /// Location of the resource, usually a `file://` URI.
    pub uri: String,
    /// Short name of the resource.
    #[serde(default)]
    pub name: String,
    /// Human readable title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

tagged_enum!(
    /// One block of message content.
    ContentBlock [tag = "type"] {
        /// Plain or Markdown text.
        Text(TextContent) = "text",
        /// An image.
        Image(MediaContent) = "image",
        /// A link to a resource.
        ResourceLink(ResourceLink) = "resource_link",
    }
);

impl ContentBlock {
    /// A text block.
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(TextContent { text: text.into() })
    }

    /// The text of a text block, `None` for every other kind.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(&text.text),
            _ => None,
        }
    }
}

/// A streamed piece of a user message, agent message or agent thought.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentChunk {
    /// The piece of content; append it to the message being built.
    pub content: ContentBlock,
    /// Identifier of the message the chunk belongs to, when the agent sends
    /// one. A new id means a new message started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

string_enum!(
    /// Category of a tool, for choosing an icon and a presentation.
    ToolKind {
        /// Reads files or data.
        Read = "read",
        /// Modifies files or content.
        Edit = "edit",
        /// Deletes files or data.
        Delete = "delete",
        /// Moves or renames files.
        Move = "move",
        /// Searches for information.
        Search = "search",
        /// Runs a command or code.
        Execute = "execute",
        /// Internal reasoning or planning.
        Think = "think",
        /// Fetches external data.
        Fetch = "fetch",
        /// Switches the session mode.
        SwitchMode = "switch_mode",
    }
);

impl Default for ToolKind {
    fn default() -> Self {
        Self::Other("other".to_string())
    }
}

string_enum!(
    /// Progress of a tool call.
    ToolCallStatus {
        /// Not started yet (input is streaming or approval is awaited).
        Pending = "pending",
        /// Running.
        InProgress = "in_progress",
        /// Finished successfully.
        Completed = "completed",
        /// Finished with an error.
        Failed = "failed",
    }
);

// The enum comes from `string_enum!`, which cannot mark a default variant.
#[allow(clippy::derivable_impls)]
impl Default for ToolCallStatus {
    fn default() -> Self {
        Self::Pending
    }
}

/// Ordinary content produced by a tool call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallContentBlock {
    /// The content.
    pub content: ContentBlock,
}

/// A file modification made or proposed by a tool call.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diff {
    /// The file being changed.
    pub path: PathBuf,
    /// Previous content; `None` for a new file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_text: Option<String>,
    /// Content after the change.
    #[serde(default)]
    pub new_text: String,
}

tagged_enum!(
    /// One piece of output of a tool call.
    ToolCallContent [tag = "type"] {
        /// Text, images or resources.
        Content(ToolCallContentBlock) = "content",
        /// A file modification.
        Diff(Diff) = "diff",
    }
);

/// A file (and optionally a line) a tool call is working on.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallLocation {
    /// The file.
    pub path: PathBuf,
    /// Line number, when known.
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

/// A tool call the agent started (`tool_call` session update).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
    /// Identifier, unique within the session.
    pub tool_call_id: ToolCallId,
    /// Human readable description of what the tool does.
    #[serde(default)]
    pub title: String,
    /// Category of the tool.
    #[serde(default, deserialize_with = "lenient")]
    pub kind: ToolKind,
    /// Progress.
    #[serde(default, deserialize_with = "lenient")]
    pub status: ToolCallStatus,
    /// Output produced so far.
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub content: Vec<ToolCallContent>,
    /// Files the tool works on.
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<ToolCallLocation>,
    /// Raw input of the tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<Value>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

impl ToolCall {
    /// Applies a `tool_call_update` to this tool call: every field present in
    /// the update replaces the current one.
    pub fn apply(&mut self, update: &ToolCallUpdate) {
        if let Some(title) = &update.title {
            self.title = title.clone();
        }
        if let Some(kind) = &update.kind {
            self.kind = kind.clone();
        }
        if let Some(status) = &update.status {
            self.status = status.clone();
        }
        if let Some(content) = &update.content {
            self.content = content.clone();
        }
        if let Some(locations) = &update.locations {
            self.locations = locations.clone();
        }
        if let Some(raw_input) = &update.raw_input {
            self.raw_input = Some(raw_input.clone());
        }
        if let Some(meta) = &update.meta {
            self.meta = Some(meta.clone());
        }
    }
}

/// A change to a tool call (`tool_call_update` session update, and the tool
/// call description inside a permission request). Absent fields are unchanged.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallUpdate {
    /// The tool call that changed.
    pub tool_call_id: ToolCallId,
    /// New title.
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// New category.
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<ToolKind>,
    /// New progress.
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<ToolCallStatus>,
    /// Replacement for the whole output.
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<Vec<ToolCallContent>>,
    /// Replacement for the locations.
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locations: Option<Vec<ToolCallLocation>>,
    /// New raw input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<Value>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

string_enum!(
    /// Importance of a plan entry.
    PlanEntryPriority {
        /// Critical to the task.
        High = "high",
        /// Important.
        Medium = "medium",
        /// Nice to have.
        Low = "low",
    }
);

// The enum comes from `string_enum!`, which cannot mark a default variant.
#[allow(clippy::derivable_impls)]
impl Default for PlanEntryPriority {
    fn default() -> Self {
        Self::Medium
    }
}

string_enum!(
    /// Progress of a plan entry.
    PlanEntryStatus {
        /// Not started.
        Pending = "pending",
        /// Being worked on.
        InProgress = "in_progress",
        /// Done.
        Completed = "completed",
    }
);

// The enum comes from `string_enum!`, which cannot mark a default variant.
#[allow(clippy::derivable_impls)]
impl Default for PlanEntryStatus {
    fn default() -> Self {
        Self::Pending
    }
}

/// One task of the agent's plan.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanEntry {
    /// What the task is.
    #[serde(default)]
    pub content: String,
    /// How important it is.
    #[serde(default, deserialize_with = "lenient")]
    pub priority: PlanEntryPriority,
    /// How far it is.
    #[serde(default, deserialize_with = "lenient")]
    pub status: PlanEntryStatus,
}

/// The agent's plan. Every `plan` update carries the complete list and
/// replaces the previous one.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// All tasks, in order.
    #[serde(default, deserialize_with = "lenient")]
    pub entries: Vec<PlanEntry>,
}

/// Money spent by the session so far.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cost {
    /// The amount.
    #[serde(default)]
    pub amount: f64,
    /// ISO 4217 currency code.
    #[serde(default)]
    pub currency: String,
}

/// Context window usage of the session.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageUpdate {
    /// Tokens currently in the context window.
    #[serde(default, deserialize_with = "lenient")]
    pub used: u64,
    /// Size of the context window in tokens.
    #[serde(default, deserialize_with = "lenient")]
    pub size: u64,
    /// Cumulative cost, when the agent reports it.
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
}

tagged_enum!(
    /// What a thread did. A kind that is not known arrives as [`SessionUpdate::Unknown`] with
    /// the raw JSON.
    SessionUpdate [tag = "sessionUpdate"] {
        /// A piece of the user's message (sent when a session is replayed).
        UserMessageChunk(ContentChunk) = "user_message_chunk",
        /// A piece of the agent's answer.
        AgentMessageChunk(ContentChunk) = "agent_message_chunk",
        /// A piece of the agent's reasoning ("thinking").
        AgentThoughtChunk(ContentChunk) = "agent_thought_chunk",
        /// A tool call started.
        ToolCall(ToolCall) = "tool_call",
        /// A tool call changed.
        ToolCallUpdate(ToolCallUpdate) = "tool_call_update",
        /// The agent's plan (complete replacement).
        Plan(Plan) = "plan",
        /// Context window usage changed.
        UsageUpdate(UsageUpdate) = "usage_update",
    }
);

string_enum!(
    /// What choosing a permission option means.
    PermissionOptionKind {
        /// Allow this one operation.
        AllowOnce = "allow_once",
        /// Allow this operation and remember the choice.
        AllowAlways = "allow_always",
        /// Reject this one operation.
        RejectOnce = "reject_once",
        /// Reject this operation and remember the choice.
        RejectAlways = "reject_always",
    }
);

impl PermissionOptionKind {
    /// Whether the option lets the tool call proceed.
    pub fn is_allow(&self) -> bool {
        matches!(self, Self::AllowOnce | Self::AllowAlways)
    }
}

/// One choice of a permission request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionOption {
    /// Identifier to send back when the user picks this option.
    pub option_id: PermissionOptionId,
    /// Label to show to the user.
    #[serde(default)]
    pub name: String,
    /// What the option means.
    pub kind: PermissionOptionKind,
}

/// The answer to a permission request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PermissionOutcome {
    /// The turn was cancelled before the user chose.
    Cancelled,
    /// The user picked an option.
    #[serde(rename_all = "camelCase")]
    Selected {
        /// The chosen option.
        option_id: PermissionOptionId,
    },
}

impl PermissionOutcome {
    /// The outcome for a chosen option.
    pub fn selected(option_id: impl Into<PermissionOptionId>) -> Self {
        Self::Selected {
            option_id: option_id.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn session_update_round_trips_known_kinds() {
        let raw = json!({
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "hi"},
            "messageId": "m1",
            "_meta": {"k": 1},
            "futureField": true,
        });
        let update = SessionUpdate::from_value(raw);
        let SessionUpdate::AgentMessageChunk(chunk) = &update else {
            panic!("wrong variant: {update:?}");
        };
        assert_eq!(chunk.content.as_text(), Some("hi"));
        assert_eq!(chunk.message_id.as_deref(), Some("m1"));
        assert_eq!(chunk.meta, Some(json!({"k": 1})));

        let back = serde_json::to_value(&update).unwrap();
        assert_eq!(back["sessionUpdate"], "agent_message_chunk");
        assert_eq!(back["content"]["type"], "text");
        let again: SessionUpdate = serde_json::from_value(back).unwrap();
        assert_eq!(again, update);
    }

    #[test]
    fn unknown_and_malformed_updates_become_unknown() {
        let raw = json!({"sessionUpdate": "frobnicate", "x": 1});
        let update = SessionUpdate::from_value(raw.clone());
        assert_eq!(update, SessionUpdate::Unknown(raw.clone()));
        assert_eq!(update.kind(), Some("frobnicate"));
        assert_eq!(serde_json::to_value(&update).unwrap(), raw);

        // A known kind without its required field is kept raw as well.
        let raw = json!({"sessionUpdate": "tool_call", "title": "no id"});
        assert_eq!(
            SessionUpdate::from_value(raw.clone()),
            SessionUpdate::Unknown(raw)
        );

        let raw = json!(["not", "an", "object"]);
        assert_eq!(
            SessionUpdate::from_value(raw.clone()),
            SessionUpdate::Unknown(raw)
        );
    }

    #[test]
    fn tool_call_is_lenient_about_optional_fields() {
        let raw = json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "t1",
            "title": "Edit file",
            "kind": "teleport",
            "status": 17,
            "content": [
                {"type": "content", "content": {"type": "text", "text": "out"}},
                {"type": "diff", "path": "/a.rs", "oldText": null, "newText": "x"},
                {"type": "hologram", "data": 1},
            ],
            "locations": "nowhere",
        });
        let SessionUpdate::ToolCall(call) = SessionUpdate::from_value(raw) else {
            panic!("wrong variant");
        };
        assert_eq!(call.kind, ToolKind::Other("teleport".into()));
        assert_eq!(call.status, ToolCallStatus::Pending);
        assert_eq!(call.content.len(), 3);
        assert!(matches!(call.content[0], ToolCallContent::Content(_)));
        let ToolCallContent::Diff(diff) = &call.content[1] else {
            panic!("not a diff");
        };
        assert_eq!(diff.old_text, None);
        assert_eq!(diff.new_text, "x");
        assert!(matches!(call.content[2], ToolCallContent::Unknown(_)));
        assert!(call.locations.is_empty());
    }

    #[test]
    fn tool_call_update_applies_only_present_fields() {
        let mut call = ToolCall {
            tool_call_id: "t1".into(),
            title: "Run".into(),
            kind: ToolKind::Execute,
            ..ToolCall::default()
        };
        let update: ToolCallUpdate = serde_json::from_value(json!({
            "toolCallId": "t1",
            "status": "in_progress",
        }))
        .unwrap();
        call.apply(&update);
        assert_eq!(call.status, ToolCallStatus::InProgress);
        assert_eq!(call.title, "Run");
        assert_eq!(call.kind, ToolKind::Execute);
    }

    #[test]
    fn permission_outcome_wire_format() {
        assert_eq!(
            serde_json::to_value(PermissionOutcome::selected("allow")).unwrap(),
            json!({"outcome": "selected", "optionId": "allow"})
        );
        assert_eq!(
            serde_json::to_value(PermissionOutcome::Cancelled).unwrap(),
            json!({"outcome": "cancelled"})
        );
    }

    #[test]
    fn stop_reason_keeps_unknown_values() {
        let response: PromptResponse =
            serde_json::from_value(json!({"stopReason": "exploded"})).unwrap();
        assert_eq!(response.stop_reason, StopReason::Other("exploded".into()));
        assert_eq!(
            serde_json::to_value(&response).unwrap(),
            json!({"stopReason": "exploded"})
        );
        let response: PromptResponse =
            serde_json::from_value(json!({"stopReason": "end_turn"})).unwrap();
        assert_eq!(response.stop_reason, StopReason::EndTurn);
    }
}
