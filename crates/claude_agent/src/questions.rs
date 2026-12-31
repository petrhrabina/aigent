//! What Claude or an MCP server asks the user.

use std::fmt;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::outgoing::Reply;

/// A question whether Claude may use a tool. Dropped without an answer, it is a no.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Permission {
    /// [`Event::Withdrawn`](crate::Event::Withdrawn) takes the question back by this id.
    #[serde(skip)]
    pub id: u64,
    /// The name of the tool.
    pub tool_name: String,
    /// The parameters. For `AskUserQuestion` they are the questions.
    pub input: Value,
    /// Id of the call, the same as in [`Block::ToolUse`](crate::Block::ToolUse).
    #[serde(rename = "toolUseID", default)]
    pub tool_use_id: String,
    /// The whole question for the user, when Claude Code has one.
    pub title: Option<String>,
    /// What the tool is going to do.
    pub description: Option<String>,
    /// Rules that [`allow_always`](Self::allow_always) would add.
    #[serde(default)]
    pub suggestions: Vec<Value>,
    /// The other fields.
    #[serde(flatten)]
    pub other: Map<String, Value>,
    #[serde(skip)]
    reply: Reply,
}

impl Permission {
    pub(crate) fn asked(mut self, reply: Reply) -> Self {
        self.id = reply.id();
        self.reply =
            reply.or(json!({ "behavior": "deny", "message": "Nobody answered" }));
        self
    }

    /// Yes, this once.
    pub fn allow(self) {
        self.reply
            .send(&json!({ "behavior": "allow", "updatedInput": self.input }));
    }

    /// Yes, but with other parameters. An answer to `AskUserQuestion` is its input with the object
    /// `answers` added, from a question to the chosen label.
    pub fn allow_with(self, input: impl Into<Value>) {
        self.reply
            .send(&json!({ "behavior": "allow", "updatedInput": input.into() }));
    }

    /// Yes, and do not ask again: adds the rules from [`suggestions`](Self::suggestions).
    pub fn allow_always(self) {
        self.reply.send(&json!({
            "behavior": "allow",
            "updatedInput": self.input,
            "updatedPermissions": self.suggestions,
        }));
    }

    /// No, and Claude reads why.
    pub fn deny(self, reason: &str) {
        self.reply
            .send(&json!({ "behavior": "deny", "message": reason }));
    }
}

impl fmt::Debug for Permission {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Permission")
            .field("id", &self.id)
            .field("tool_name", &self.tool_name)
            .field("input", &self.input)
            .finish_non_exhaustive()
    }
}

/// An MCP server asks the user to fill in a form or to open a page. Dropped without an answer, it is
/// cancelled.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Elicitation {
    /// [`Event::Withdrawn`](crate::Event::Withdrawn) takes the question back by this id.
    #[serde(skip)]
    pub id: u64,
    /// The name of the server.
    pub server_name: String,
    /// What the server wants.
    pub message: String,
    /// The page to open, for example to log in. Otherwise it is a form.
    pub url: Option<String>,
    /// The news with the subtype `elicitation_complete` say by this id that the page is done.
    pub elicitation_id: Option<String>,
    /// JSON Schema of the form: an object whose properties are texts, numbers, booleans and enums.
    pub requested_schema: Option<Value>,
    /// The other fields.
    #[serde(flatten)]
    pub other: Map<String, Value>,
    #[serde(skip)]
    reply: Reply,
}

impl Elicitation {
    pub(crate) fn asked(mut self, reply: Reply) -> Self {
        self.id = reply.id();
        self.reply = reply.or(json!({ "action": "cancel" }));
        self
    }

    /// The user filled in the form.
    pub fn accept(self, content: &Map<String, Value>) {
        self.reply
            .send(&json!({ "action": "accept", "content": content }));
    }

    /// The user agreed to open the page.
    pub fn open(self) {
        self.reply.send(&json!({ "action": "accept" }));
    }

    /// The user said no.
    pub fn decline(self) {
        self.reply.send(&json!({ "action": "decline" }));
    }
}

impl fmt::Debug for Elicitation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Elicitation")
            .field("id", &self.id)
            .field("server_name", &self.server_name)
            .field("message", &self.message)
            .finish_non_exhaustive()
    }
}
