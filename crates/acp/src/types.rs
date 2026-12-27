//! Serde types for ACP protocol version 1.
//!
//! The types are written by hand instead of taken from the
//! `agent-client-protocol-schema` crate. They are deliberately tolerant:
//!
//! * unknown fields are ignored,
//! * every tagged union has an `Unknown` variant that keeps the raw JSON,
//! * every string enumeration has an `Other` variant,
//! * a malformed optional field falls back to its default (logged at WARN)
//!   instead of failing the whole message,
//! * `_meta` is preserved verbatim wherever the protocol allows it.
//!
//! All types are `Clone + Debug + Serialize + Deserialize`, so events can be
//! forwarded over another RPC boundary unchanged.

use std::{fmt, path::PathBuf};

use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

/// The ACP protocol version this crate speaks.
pub const PROTOCOL_VERSION: u16 = 1;

/// Deserializes a field, falling back to `T::default()` when the value is
/// `null` or has an unexpected shape. The oddity is logged, never hidden.
fn lenient<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + DeserializeOwned,
{
    let value = Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(T::default());
    }
    match T::deserialize(&value) {
        Ok(parsed) => Ok(parsed),
        Err(err) => {
            tracing::warn!(
                "acp: ignoring malformed {} field: {err}",
                std::any::type_name::<T>()
            );
            Ok(T::default())
        }
    }
}

/// Defines a string newtype used as a protocol identifier.
macro_rules! string_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(
            Debug,
            Clone,
            Default,
            PartialEq,
            Eq,
            Hash,
            PartialOrd,
            Ord,
            Serialize,
            Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// Creates the identifier from anything string-like.
            pub fn new(id: impl Into<String>) -> Self {
                Self(id.into())
            }

            /// Returns the identifier as a string slice.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<String> for $name {
            fn from(id: String) -> Self {
                Self(id)
            }
        }

        impl From<&str> for $name {
            fn from(id: &str) -> Self {
                Self(id.to_string())
            }
        }
    };
}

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
string_id!(
    /// Identifier of a session mode (for example `default` or `plan`).
    SessionModeId
);

/// Defines a string enumeration whose unknown values are kept in `Other`.
macro_rules! string_enum {
    (
        $(#[$meta:meta])*
        $name:ident { $($(#[$vmeta:meta])* $variant:ident = $text:literal,)+ }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[$vmeta])* $variant,)+
            /// A value this crate does not know, kept as sent.
            Other(String),
        }

        impl $name {
            /// Returns the wire representation.
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $text,)+
                    Self::Other(other) => other,
                }
            }
        }

        impl From<&str> for $name {
            fn from(text: &str) -> Self {
                match text {
                    $($text => Self::$variant,)+
                    other => Self::Other(other.to_string()),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(
                &self,
                serializer: S,
            ) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(
                deserializer: D,
            ) -> Result<Self, D::Error> {
                let text = String::deserialize(deserializer)?;
                Ok(Self::from(text.as_str()))
            }
        }
    };
}

/// Defines an internally tagged union whose unknown or malformed members are
/// kept as raw JSON in an `Unknown` variant instead of failing to parse.
macro_rules! tagged_enum {
    (
        $(#[$meta:meta])*
        $name:ident [tag = $tag:literal] {
            $($(#[$vmeta:meta])* $variant:ident($ty:ty) = $kind:literal,)+
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq)]
        pub enum $name {
            $($(#[$vmeta])* $variant($ty),)+
            /// A member this crate does not know (or could not parse), kept
            /// as the raw JSON object that was received.
            Unknown(Value),
        }

        impl $name {
            /// Name of the JSON field that selects the variant.
            pub const TAG: &'static str = $tag;

            /// Converts raw JSON into the typed form. Never fails: anything
            /// unrecognised becomes [`Self::Unknown`].
            pub fn from_value(value: Value) -> Self {
                let kind = value.get($tag).and_then(Value::as_str);
                match kind {
                    $(Some($kind) => match <$ty>::deserialize(&value) {
                        Ok(inner) => Self::$variant(inner),
                        Err(err) => {
                            tracing::warn!(
                                "acp: malformed `{}` ({} = {:?}): {err}",
                                stringify!($name),
                                $tag,
                                $kind,
                            );
                            Self::Unknown(value)
                        }
                    },)+
                    Some(other) => {
                        tracing::debug!(
                            "acp: unknown `{}` ({} = {other:?})",
                            stringify!($name),
                            $tag,
                        );
                        Self::Unknown(value)
                    }
                    None => {
                        tracing::warn!(
                            "acp: `{}` without a `{}` field",
                            stringify!($name),
                            $tag,
                        );
                        Self::Unknown(value)
                    }
                }
            }

            /// The value of the tag field, if there is one.
            pub fn kind(&self) -> Option<&str> {
                match self {
                    $(Self::$variant(_) => Some($kind),)+
                    Self::Unknown(value) => value.get($tag).and_then(Value::as_str),
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(
                &self,
                serializer: S,
            ) -> Result<S::Ok, S::Error> {
                match self {
                    $(Self::$variant(inner) => {
                        let mut value = serde_json::to_value(inner)
                            .map_err(serde::ser::Error::custom)?;
                        if let Value::Object(map) = &mut value {
                            map.insert($tag.to_string(), Value::from($kind));
                        }
                        value.serialize(serializer)
                    })+
                    Self::Unknown(value) => value.serialize(serializer),
                }
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(
                deserializer: D,
            ) -> Result<Self, D::Error> {
                Ok(Self::from_value(Value::deserialize(deserializer)?))
            }
        }
    };
}

// ---------------------------------------------------------------------------
// initialize / authenticate
// ---------------------------------------------------------------------------

/// Name and version of a client or an agent implementation.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Implementation {
    /// Programmatic name.
    #[serde(default)]
    pub name: String,
    /// Human readable name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Version string.
    #[serde(default)]
    pub version: String,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

impl Implementation {
    /// Creates an implementation description from a name and a version.
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            title: None,
            version: version.into(),
            meta: None,
        }
    }
}

/// File system abilities the client offers to the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSystemCapabilities {
    /// Whether the client serves `fs/read_text_file`.
    #[serde(default)]
    pub read_text_file: bool,
    /// Whether the client serves `fs/write_text_file`.
    #[serde(default)]
    pub write_text_file: bool,
}

/// What the client can do for the agent.
///
/// The default advertises nothing: no file system access and no terminals,
/// which is all this crate implements. Further capabilities can be put into
/// [`ClientCapabilities::extra`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientCapabilities {
    /// File system abilities (all off by default).
    #[serde(default)]
    pub fs: FileSystemCapabilities,
    /// Whether the client serves the `terminal/*` methods (off by default).
    #[serde(default)]
    pub terminal: bool,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    /// Capabilities this crate has no field for.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Parameters of `initialize`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeRequest {
    /// Protocol version the client wants; use [`PROTOCOL_VERSION`].
    pub protocol_version: u16,
    /// What the client offers.
    #[serde(default)]
    pub client_capabilities: ClientCapabilities,
    /// Who the client is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_info: Option<Implementation>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

impl InitializeRequest {
    /// A version 1 request that advertises no capabilities.
    pub fn new(client_info: Implementation) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            client_capabilities: ClientCapabilities::default(),
            client_info: Some(client_info),
            meta: None,
        }
    }
}

/// Kinds of prompt content the agent accepts besides text and resource links.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptCapabilities {
    /// Image content blocks are accepted.
    #[serde(default)]
    pub image: bool,
    /// Audio content blocks are accepted.
    #[serde(default)]
    pub audio: bool,
    /// Embedded resource content blocks are accepted.
    #[serde(default)]
    pub embedded_context: bool,
}

/// What the agent can do.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCapabilities {
    /// Whether `session/load` is available.
    #[serde(default, deserialize_with = "lenient")]
    pub load_session: bool,
    /// Accepted prompt content.
    #[serde(default, deserialize_with = "lenient")]
    pub prompt_capabilities: PromptCapabilities,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    /// Capabilities this crate has no field for.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One way to authenticate with the agent.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMethod {
    /// Identifier to pass to `authenticate`.
    pub id: String,
    /// Human readable name.
    #[serde(default)]
    pub name: String,
    /// Optional explanation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    /// Fields this crate has no field for (for example `type`).
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Result of `initialize`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResponse {
    /// Protocol version the agent chose. Anything other than
    /// [`PROTOCOL_VERSION`] means the agent cannot be used by this crate.
    #[serde(default)]
    pub protocol_version: u16,
    /// What the agent can do.
    #[serde(default, deserialize_with = "lenient")]
    pub agent_capabilities: AgentCapabilities,
    /// Ways to authenticate; empty when none is needed or offered.
    #[serde(default, deserialize_with = "lenient")]
    pub auth_methods: Vec<AuthMethod>,
    /// Who the agent is.
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_info: Option<Implementation>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

impl InitializeResponse {
    /// Whether the agent agreed to the protocol version this crate speaks.
    pub fn is_supported_version(&self) -> bool {
        self.protocol_version == PROTOCOL_VERSION
    }
}

/// Parameters of `authenticate`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthenticateRequest {
    /// One of the ids from [`InitializeResponse::auth_methods`].
    pub method_id: String,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

// ---------------------------------------------------------------------------
// sessions
// ---------------------------------------------------------------------------

/// Parameters of `session/new`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSessionRequest {
    /// Working directory of the session; must be absolute.
    pub cwd: PathBuf,
    /// MCP servers the agent should connect to, as raw protocol objects.
    #[serde(default)]
    pub mcp_servers: Vec<Value>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

impl NewSessionRequest {
    /// A request for a session in `cwd` without MCP servers.
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: cwd.into(),
            mcp_servers: Vec::new(),
            meta: None,
        }
    }
}

/// One mode a session can be in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionMode {
    /// Identifier to pass to `session/set_mode`.
    pub id: SessionModeId,
    /// Human readable name.
    #[serde(default)]
    pub name: String,
    /// Optional explanation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// The modes of a session and the one that is active.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionModeState {
    /// The active mode.
    pub current_mode_id: SessionModeId,
    /// Every mode that can be selected.
    #[serde(default, deserialize_with = "lenient")]
    pub available_modes: Vec<SessionMode>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// Result of `session/new`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSessionResponse {
    /// Identifier of the new session.
    pub session_id: SessionId,
    /// Modes of the session, if the agent has modes.
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modes: Option<SessionModeState>,
    /// Configuration options of the session (model, effort, ...) as raw
    /// protocol objects; pass ids and values to
    /// [`Client::set_config_option`](crate::Client::set_config_option).
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_options: Option<Vec<Value>>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// Parameters of `session/set_mode`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetSessionModeRequest {
    /// The session to change.
    pub session_id: SessionId,
    /// The mode to activate.
    pub mode_id: SessionModeId,
}

/// Parameters of `session/set_config_option`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetSessionConfigOptionRequest {
    /// The session to change.
    pub session_id: SessionId,
    /// Identifier of the option.
    pub config_id: String,
    /// New value: the id of a select value, or a boolean.
    pub value: Value,
    /// For boolean options the protocol wants `"type": "boolean"` here.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub value_type: Option<String>,
}

/// Parameters of `session/prompt`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptRequest {
    /// The session to send the message to.
    pub session_id: SessionId,
    /// The user message.
    pub prompt: Vec<ContentBlock>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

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
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// Parameters of the `session/cancel` notification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelNotification {
    /// The session whose turn should stop.
    pub session_id: SessionId,
}

// ---------------------------------------------------------------------------
// content
// ---------------------------------------------------------------------------

/// A piece of text.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextContent {
    /// The text (Markdown in agent messages).
    pub text: String,
    /// Display hints as a raw protocol object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Value>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// Base64 encoded image or audio data.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaContent {
    /// Base64 encoded bytes.
    pub data: String,
    /// MIME type of the data.
    #[serde(default)]
    pub mime_type: String,
    /// Where the data came from (images only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    /// Display hints as a raw protocol object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Value>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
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
    /// Optional explanation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// MIME type, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    /// Size in bytes, when known.
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<i64>,
    /// Display hints as a raw protocol object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Value>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// The contents of an embedded resource: `text` for text resources, `blob`
/// (base64) for binary ones.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceContents {
    /// Location of the resource.
    pub uri: String,
    /// MIME type, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    /// Text of a text resource.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Base64 data of a binary resource.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob: Option<String>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// A resource whose contents travel inside the message.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddedResource {
    /// The resource.
    pub resource: ResourceContents,
    /// Display hints as a raw protocol object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Value>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

tagged_enum!(
    /// One block of message content.
    ContentBlock [tag = "type"] {
        /// Plain or Markdown text.
        Text(TextContent) = "text",
        /// An image.
        Image(MediaContent) = "image",
        /// An audio clip.
        Audio(MediaContent) = "audio",
        /// A link to a resource.
        ResourceLink(ResourceLink) = "resource_link",
        /// A resource with its contents.
        Resource(EmbeddedResource) = "resource",
    }
);

impl ContentBlock {
    /// A text block.
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(TextContent {
            text: text.into(),
            annotations: None,
            meta: None,
        })
    }

    /// The text of a text block, `None` for every other kind.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(&text.text),
            _ => None,
        }
    }
}

impl From<&str> for ContentBlock {
    fn from(text: &str) -> Self {
        Self::text(text)
    }
}

impl From<String> for ContentBlock {
    fn from(text: String) -> Self {
        Self::text(text)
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

// ---------------------------------------------------------------------------
// tool calls
// ---------------------------------------------------------------------------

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
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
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
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// A terminal whose output belongs to a tool call. Only sent to clients that
/// advertise the terminal capability, which this crate does not.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalReference {
    /// Identifier of the terminal.
    pub terminal_id: String,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

tagged_enum!(
    /// One piece of output of a tool call.
    ToolCallContent [tag = "type"] {
        /// Text, images or resources.
        Content(ToolCallContentBlock) = "content",
        /// A file modification.
        Diff(Diff) = "diff",
        /// A live terminal.
        Terminal(TerminalReference) = "terminal",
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
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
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
    /// Raw output of the tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<Value>,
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
        if let Some(raw_output) = &update.raw_output {
            self.raw_output = Some(raw_output.clone());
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
    /// New raw output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<Value>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

// ---------------------------------------------------------------------------
// plan and the smaller updates
// ---------------------------------------------------------------------------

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
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// The agent's plan. Every `plan` update carries the complete list and
/// replaces the previous one.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// All tasks, in order.
    #[serde(default, deserialize_with = "lenient")]
    pub entries: Vec<PlanEntry>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// A slash command the agent offers.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableCommand {
    /// Name without the leading slash.
    pub name: String,
    /// What the command does.
    #[serde(default)]
    pub description: String,
    /// Input specification as a raw protocol object (for example
    /// `{"hint": "..."}`), when the command takes input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// The complete list of commands that are available now.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableCommandsUpdate {
    /// The commands.
    #[serde(default, deserialize_with = "lenient")]
    pub available_commands: Vec<AvailableCommand>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// The session switched to another mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentModeUpdate {
    /// The mode that is active now.
    pub current_mode_id: SessionModeId,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// The configuration options of the session changed.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigOptionUpdate {
    /// The complete list of options as raw protocol objects.
    #[serde(default, deserialize_with = "lenient")]
    pub config_options: Vec<Value>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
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
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// Metadata of the session changed. Absent fields are unchanged.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfoUpdate {
    /// New title of the session.
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// ISO 8601 time of the last activity.
    #[serde(default, deserialize_with = "lenient")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

tagged_enum!(
    /// The payload of a `session/update` notification.
    ///
    /// Kinds this crate does not model (the protocol keeps growing) arrive as
    /// [`SessionUpdate::Unknown`] with the raw JSON.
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
        /// The available slash commands changed.
        AvailableCommandsUpdate(AvailableCommandsUpdate) = "available_commands_update",
        /// The session mode changed.
        CurrentModeUpdate(CurrentModeUpdate) = "current_mode_update",
        /// The configuration options changed.
        ConfigOptionUpdate(ConfigOptionUpdate) = "config_option_update",
        /// Context window usage changed.
        UsageUpdate(UsageUpdate) = "usage_update",
        /// Session metadata changed.
        SessionInfoUpdate(SessionInfoUpdate) = "session_info_update",
    }
);

/// Parameters of the `session/update` notification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionNotification {
    /// The session the update belongs to.
    pub session_id: SessionId,
    /// The update.
    pub update: SessionUpdate,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

// ---------------------------------------------------------------------------
// permissions
// ---------------------------------------------------------------------------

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
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// Parameters of the `session/request_permission` request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestPermissionRequest {
    /// The session that asks.
    pub session_id: SessionId,
    /// The tool call that needs approval.
    pub tool_call: ToolCallUpdate,
    /// The choices to offer.
    #[serde(default)]
    pub options: Vec<PermissionOption>,
    /// Extension data.
    #[serde(default, rename = "_meta", skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// Local handle of a pending permission request, unique per connection.
///
/// It is not the JSON-RPC id the agent used; the client keeps that mapping.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct PermissionRequestId(pub u64);

impl fmt::Display for PermissionRequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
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

/// Result of `session/request_permission`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestPermissionResponse {
    /// What the user decided.
    pub outcome: PermissionOutcome,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn session_update_round_trips_known_kinds() {
        let raw = json!({
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "hi", "_meta": {"k": 1}},
            "messageId": "m1",
            "futureField": true,
        });
        let update = SessionUpdate::from_value(raw);
        let SessionUpdate::AgentMessageChunk(chunk) = &update else {
            panic!("wrong variant: {update:?}");
        };
        assert_eq!(chunk.content.as_text(), Some("hi"));
        assert_eq!(chunk.message_id.as_deref(), Some("m1"));
        let ContentBlock::Text(text) = &chunk.content else {
            panic!("not text");
        };
        assert_eq!(text.meta, Some(json!({"k": 1})));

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
        let selected = RequestPermissionResponse {
            outcome: PermissionOutcome::selected("allow"),
        };
        assert_eq!(
            serde_json::to_value(&selected).unwrap(),
            json!({"outcome": {"outcome": "selected", "optionId": "allow"}})
        );
        let cancelled = RequestPermissionResponse {
            outcome: PermissionOutcome::Cancelled,
        };
        assert_eq!(
            serde_json::to_value(&cancelled).unwrap(),
            json!({"outcome": {"outcome": "cancelled"}})
        );
    }

    #[test]
    fn initialize_request_advertises_nothing() {
        let request = InitializeRequest::new(Implementation::new("editor", "1.0"));
        assert_eq!(
            serde_json::to_value(&request).unwrap(),
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": {"readTextFile": false, "writeTextFile": false},
                    "terminal": false,
                },
                "clientInfo": {"name": "editor", "version": "1.0"},
            })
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

    #[test]
    fn initialize_response_tolerates_unknown_shapes() {
        let response: InitializeResponse = serde_json::from_value(json!({
            "protocolVersion": 1,
            "agentCapabilities": {
                "loadSession": true,
                "promptCapabilities": {"image": true},
                "sessionCapabilities": {"fork": {}},
            },
            "authMethods": [{"id": "login", "name": "Log in", "type": "agent"}],
            "agentInfo": {"name": "fake", "version": "0"},
        }))
        .unwrap();
        assert!(response.is_supported_version());
        assert!(response.agent_capabilities.load_session);
        assert!(response.agent_capabilities.prompt_capabilities.image);
        assert!(
            response
                .agent_capabilities
                .extra
                .contains_key("sessionCapabilities")
        );
        assert_eq!(response.auth_methods[0].extra["type"], "agent");
    }
}
