//! The messages of the SDK, which can be stored and read again. Every type keeps the fields it does not know in `other`, and a message
//! of an unknown kind or shape comes whole as `Other`. So a newer Claude Code breaks nothing.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A message of the SDK, live or stored.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    /// Claude said something or wants to use a tool.
    Assistant(Assistant),
    /// A message to Claude: mostly an output of a tool, in a stored conversation also of the user.
    User(User),
    /// A piece of an answer, with
    /// [`include_partial_messages`](crate::Options::include_partial_messages).
    #[serde(rename = "stream_event")]
    Stream(StreamEvent),
    /// A turn has ended.
    Result(TurnResult),
    /// News about the session, `subtype` says what: `init`, `status`, `compact_boundary`…
    System(System),
    /// A limit of the account has changed.
    #[serde(rename = "rate_limit_event")]
    RateLimit(RateLimit),
    /// Anything else, as it is.
    #[serde(untagged)]
    Other(Value),
}

/// Claude said something or wants to use a tool.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Assistant {
    /// What Claude said.
    pub message: AssistantMessage,
    /// The call of a tool this belongs to, when a subagent said it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_tool_use_id: Option<String>,
    /// Why there is no answer, for example `rate_limit`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Id of the message.
    pub uuid: String,
    /// Id of the conversation.
    pub session_id: String,
    /// The other fields.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// A message of Claude, as in the Messages API.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct AssistantMessage {
    /// Pieces of one answer share it.
    pub id: String,
    /// The model that answered.
    pub model: String,
    /// Texts, thoughts and calls of tools.
    pub content: Vec<Block>,
    /// Tokens so far.
    pub usage: Usage,
    /// The other fields.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// A message to Claude.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct User {
    /// What Claude was told.
    pub message: UserMessage,
    /// The call of a tool this belongs to, when a subagent was told it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_tool_use_id: Option<String>,
    /// Whether Claude Code wrote it for itself as a summary at a compaction.
    #[serde(rename = "isCompactSummary", skip_serializing_if = "is_false")]
    pub is_compact_summary: bool,
    /// The output of a tool as data, its shape depends on the tool.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_use_result: Option<Value>,
    /// Id of the message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
    /// Id of the conversation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The other fields.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// What Claude was told.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct UserMessage {
    /// The text, or outputs of tools.
    pub content: Content,
    /// The other fields.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// A text, or blocks.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Content {
    /// Only a text.
    Text(String),
    /// Several parts.
    Blocks(Vec<Block>),
}

/// A part of a message.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    /// A text for the user, in Markdown.
    Text {
        /// The text.
        text: String,
        /// The other fields.
        #[serde(flatten)]
        other: Map<String, Value>,
    },
    /// What Claude thought before the answer.
    Thinking {
        /// The thoughts, empty when they are kept secret.
        thinking: String,
        /// The other fields.
        #[serde(flatten)]
        other: Map<String, Value>,
    },
    /// Claude uses a tool.
    ToolUse {
        /// The output comes later under this id.
        id: String,
        /// The name, `mcp__host__{name}` is a tool of this program.
        name: String,
        /// The parameters.
        input: Value,
        /// The other fields.
        #[serde(flatten)]
        other: Map<String, Value>,
    },
    /// The output of a tool.
    ToolResult {
        /// Id of the call.
        tool_use_id: String,
        /// The output.
        #[serde(default)]
        content: Content,
        /// Whether the tool failed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        is_error: Option<bool>,
        /// The other fields.
        #[serde(flatten)]
        other: Map<String, Value>,
    },
    /// Anything else, as it is: an image, a search on the web…
    #[serde(untagged)]
    Other(Value),
}

/// A piece of an answer.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct StreamEvent {
    /// An event of the Messages API.
    pub event: Value,
    /// The call of a tool this belongs to, when a subagent said it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_tool_use_id: Option<String>,
    /// Id of the conversation.
    pub session_id: String,
    /// The other fields.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// The end of a turn.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct TurnResult {
    /// `success`, or why the turn has ended: `error_max_turns`, `error_during_execution`…
    pub subtype: String,
    /// Whether it failed. An error of the API has the subtype `success` and this is true.
    pub is_error: bool,
    /// The last text of Claude.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    /// What went wrong.
    pub errors: Vec<String>,
    /// The output in the shape that was asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structured_output: Option<Value>,
    /// What the conversation has cost since it was opened, by the prices of the API.
    pub total_cost_usd: f64,
    /// How many times Claude was asked.
    pub num_turns: u64,
    /// How long it took.
    pub duration_ms: f64,
    /// Tokens of the turn.
    pub usage: Usage,
    /// Id of the conversation.
    pub session_id: String,
    /// The other fields.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// News about the session.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct System {
    /// What it is about: `init`, `status`, `compact_boundary`…
    pub subtype: String,
    /// Id of the conversation.
    pub session_id: String,
    /// The other fields, they depend on the subtype.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// A limit of the account has changed. [`Session::limits`](crate::Session::limits) reads all of them.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct RateLimit {
    /// The limit.
    pub rate_limit_info: RateLimitInfo,
    /// Id of the message.
    pub uuid: String,
    /// Id of the conversation.
    pub session_id: String,
    /// The other fields.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// The limit that decides now.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RateLimitInfo {
    /// `allowed`, `allowed_warning` or `rejected`.
    pub status: String,
    /// `five_hour`, `seven_day`…
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate_limit_type: Option<String>,
    /// When it starts again, in seconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<f64>,
    /// The other fields.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// Counts of tokens.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Usage {
    /// Read at the full price.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    /// Written by Claude.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// Stored to the cache.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_creation_input_tokens: Option<u64>,
    /// Read from the cache.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read_input_tokens: Option<u64>,
    /// The other fields.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl Message {
    /// Id of the conversation, which [`Options::resume`](crate::Options::resume) takes.
    #[must_use]
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Self::Assistant(message) => Some(&message.session_id),
            Self::User(message) => message.session_id.as_deref(),
            Self::Stream(message) => Some(&message.session_id),
            Self::Result(message) => Some(&message.session_id),
            Self::System(message) => Some(&message.session_id),
            Self::RateLimit(message) => Some(&message.session_id),
            Self::Other(message) => message["session_id"].as_str(),
        }
    }
}

impl Message {
    /// Id of the message, which [`Session::edit`](crate::Session::edit) and
    /// [`Position`](crate::Position) take.
    #[must_use]
    pub fn uuid(&self) -> Option<&str> {
        match self {
            Self::Assistant(message) => Some(&message.uuid),
            Self::User(message) => message.uuid.as_deref(),
            Self::RateLimit(message) => Some(&message.uuid),
            Self::Stream(StreamEvent { other, .. })
            | Self::Result(TurnResult { other, .. })
            | Self::System(System { other, .. }) => {
                other.get("uuid").and_then(Value::as_str)
            }
            Self::Other(message) => message["uuid"].as_str(),
        }
    }
}

impl Assistant {
    /// The text without thoughts and calls of tools.
    #[must_use]
    pub fn text(&self) -> String {
        text_of(&self.message.content)
    }
}

impl Content {
    /// The text without the other blocks.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Blocks(blocks) => text_of(blocks),
        }
    }
}

impl Default for Content {
    fn default() -> Self {
        Self::Text(String::new())
    }
}

impl StreamEvent {
    /// The next piece of the text.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        self.event["delta"]["text"].as_str()
    }

    /// The next piece of the thoughts.
    #[must_use]
    pub fn thinking(&self) -> Option<&str> {
        self.event["delta"]["thinking"].as_str()
    }
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde wants a reference")]
fn is_false(value: &bool) -> bool {
    !value
}

fn text_of(blocks: &[Block]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Through a text, as it comes from the sidecar.
    fn read(message: &Value) -> Message {
        serde_json::from_str(&message.to_string()).unwrap()
    }

    #[test]
    fn an_answer_has_all_kinds_of_blocks() {
        let image = json!({ "type": "image", "source": {} });
        let message = read(&json!({
            "type": "assistant",
            "message": {
                "id": "msg_1", "type": "message", "role": "assistant", "model": "claude",
                "content": [
                    { "type": "thinking", "thinking": "Hm", "signature": "x" },
                    { "type": "text", "text": "Let me " },
                    { "type": "text", "text": "look" },
                    { "type": "tool_use", "id": "t1", "name": "Read", "input": { "path": "a" } },
                    image,
                ],
                "stop_reason": null,
                "usage": { "input_tokens": 3, "output_tokens": 5, "cache_read_input_tokens": null, "service_tier": "x" },
            },
            "parent_tool_use_id": null, "uuid": "u", "session_id": "s", "request_id": "r",
        }));

        assert_eq!(message.session_id(), Some("s"));

        let Message::Assistant(answer) = message else {
            panic!("{message:?}")
        };

        assert_eq!(answer.text(), "Let me look");
        assert_eq!(answer.other["request_id"], "r");
        assert_eq!(answer.message.usage.input_tokens, Some(3));
        assert_eq!(answer.message.usage.cache_read_input_tokens, None);
        assert_eq!(answer.message.other["stop_reason"], Value::Null);
        assert!(
            matches!(&answer.message.content[0], Block::Thinking { thinking, other } if thinking == "Hm" && other["signature"] == "x")
        );
        assert_eq!(
            answer.message.content[3],
            Block::ToolUse {
                id: "t1".to_owned(),
                name: "Read".to_owned(),
                input: json!({ "path": "a" }),
                other: Map::new(),
            }
        );
        assert_eq!(answer.message.content[4], Block::Other(image));
    }

    #[test]
    fn an_output_of_a_tool_is_a_text_or_blocks() {
        for (content, expected) in [
            (json!("done"), "done"),
            (
                json!([{ "type": "text", "text": "do" }, { "type": "image" }, { "type": "text", "text": "ne" }]),
                "done",
            ),
        ] {
            let message = read(&json!({
                "type": "user",
                "message": { "role": "user", "content": [
                    { "type": "tool_result", "tool_use_id": "t1", "content": content, "is_error": true },
                    { "type": "tool_result", "tool_use_id": "t2" },
                ] },
                "parent_tool_use_id": null, "tool_use_result": { "lines": 1 }, "uuid": "u", "session_id": "s",
            }));

            assert_eq!(message.session_id(), Some("s"));

            let Message::User(User {
                message,
                tool_use_result,
                ..
            }) = message
            else {
                panic!("{message:?}")
            };
            let Content::Blocks(blocks) = message.content else {
                panic!("{message:?}")
            };
            let [
                Block::ToolResult {
                    tool_use_id,
                    content,
                    is_error,
                    ..
                },
                Block::ToolResult {
                    content: empty,
                    is_error: None,
                    ..
                },
            ] = blocks.as_slice()
            else {
                panic!("{blocks:?}")
            };

            assert_eq!(
                (tool_use_id.as_str(), content.text().as_str(), *is_error),
                ("t1", expected, Some(true))
            );
            assert_eq!(empty.text(), "");
            assert_eq!(tool_use_result, Some(json!({ "lines": 1 })));
        }
    }

    #[test]
    fn a_stored_message_of_the_user_is_a_text() {
        let message = read(
            &json!({ "type": "user", "message": { "role": "user", "content": "Hi" } }),
        );

        assert_eq!(message.session_id(), None);

        let Message::User(User { message, .. }) = message else {
            panic!("{message:?}")
        };

        assert_eq!(message.content.text(), "Hi");
    }

    #[test]
    fn an_answer_comes_in_pieces() {
        let piece = |delta: Value| {
            let message = read(&json!({
                "type": "stream_event", "session_id": "s", "parent_tool_use_id": null, "uuid": "u",
                "event": { "type": "content_block_delta", "index": 0, "delta": delta },
            }));

            assert_eq!(message.session_id(), Some("s"));

            let Message::Stream(piece) = message else {
                panic!("{message:?}")
            };

            piece
        };
        let text = piece(json!({ "type": "text_delta", "text": "a" }));
        let thinking = piece(json!({ "type": "thinking_delta", "thinking": "b" }));

        assert_eq!((text.text(), text.thinking()), (Some("a"), None));
        assert_eq!((thinking.text(), thinking.thinking()), (None, Some("b")));
    }

    #[test]
    fn the_end_of_a_turn_says_how_it_went() {
        let message = read(&json!({
            "type": "result", "subtype": "error_max_turns", "is_error": true, "errors": ["Too long"],
            "duration_ms": 1.5, "num_turns": 4, "total_cost_usd": 0.25, "usage": { "output_tokens": 7 },
            "session_id": "s", "stop_reason": null,
        }));

        assert_eq!(message.session_id(), Some("s"));

        let Message::Result(result) = message else {
            panic!("{message:?}")
        };

        assert_eq!(result.subtype, "error_max_turns");
        assert!(result.is_error);
        assert_eq!(result.errors, ["Too long"]);
        assert_eq!((result.result, result.structured_output), (None, None));
        assert_eq!(result.num_turns, 4);
        assert!((result.total_cost_usd - 0.25).abs() < f64::EPSILON);
        assert_eq!(result.usage.output_tokens, Some(7));
    }

    #[test]
    fn news_keep_what_depends_on_their_subtype() {
        let message = read(
            &json!({ "type": "system", "subtype": "init", "session_id": "s", "model": "m" }),
        );

        assert_eq!(message.session_id(), Some("s"));

        let Message::System(news) = message else {
            panic!("{message:?}")
        };

        assert_eq!(
            (news.subtype.as_str(), &news.other["model"]),
            ("init", &json!("m"))
        );
    }

    #[test]
    fn a_changed_limit_says_which_one() {
        let raw = json!({
            "type": "rate_limit_event", "uuid": "u", "session_id": "s",
            "rate_limit_info": {
                "status": "allowed_warning", "rateLimitType": "seven_day", "resetsAt": 1_800_000_000,
                "utilization": 0.8,
            },
        });
        let message = read(&raw);

        assert_eq!(
            (message.uuid(), message.session_id()),
            (Some("u"), Some("s"))
        );

        let Message::RateLimit(RateLimit {
            rate_limit_info: info,
            ..
        }) = message
        else {
            panic!("{message:?}")
        };

        assert_eq!(
            (info.status.as_str(), info.rate_limit_type.as_deref()),
            ("allowed_warning", Some("seven_day"))
        );
        assert_eq!(info.resets_at, Some(1_800_000_000.0));
        assert_eq!(info.other["utilization"], 0.8);
    }

    #[test]
    fn every_kind_of_message_has_its_id() {
        for kind in [
            "assistant",
            "user",
            "stream_event",
            "result",
            "system",
            "rate_limit_event",
            "news",
        ] {
            let message = json!({ "type": kind, "uuid": "u", "session_id": "s" });

            assert_eq!(read(&message).uuid(), Some("u"), "{kind}");
            assert_eq!(read(&message).session_id(), Some("s"), "{kind}");
        }

        assert_eq!(read(&json!({ "type": "user" })).uuid(), None);
        assert_eq!(read(&json!({ "type": "result" })).uuid(), None);
        assert_eq!(read(&json!({ "type": "news" })).uuid(), None);
    }

    #[test]
    fn a_message_can_be_stored_and_only_a_summary_is_marked() {
        for raw in [
            json!({ "type": "user", "message": { "content": "a" }, "isCompactSummary": true }),
            json!({ "type": "user", "message": { "content": "a" } }),
        ] {
            assert_eq!(serde_json::to_value(read(&raw)).unwrap(), raw);
        }
    }

    #[test]
    fn what_is_unknown_or_has_another_shape_comes_whole() {
        for message in [
            json!({ "type": "prompt_suggestion", "session_id": "s", "info": { "a": [1] } }),
            json!({ "type": "assistant", "session_id": "s", "message": { "content": 5 } }),
            json!({ "type": "result", "session_id": "s", "num_turns": "many" }),
        ] {
            let read = read(&message);

            assert_eq!(read.session_id(), Some("s"));
            assert_eq!(read, Message::Other(message));
        }
    }
}
