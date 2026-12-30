use std::path::PathBuf;

use serde::{Serialize, Serializer};
use serde_json::{Map, Value, json};

use crate::Tool;

/// How a conversation runs. The defaults are those of Claude Code.
#[expect(clippy::struct_excessive_bools, reason = "they are those of the SDK")]
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    /// The folder Claude works in, otherwise the one of this program.
    pub cwd: Option<PathBuf>,
    /// Other folders Claude may use.
    pub additional_directories: Vec<PathBuf>,
    /// For example `haiku` or a full name, see [`About::models`](crate::About::models).
    pub model: Option<String>,
    /// How much Claude thinks.
    pub effort: Option<Effort>,
    /// What Claude is told at the beginning.
    pub system_prompt: Option<SystemPrompt>,
    /// Id of an older conversation that goes on.
    pub resume: Option<String>,
    /// Whether the resumed conversation becomes a new one and the old one stays as it is.
    pub fork_session: bool,
    /// `Some(false)` does not store the conversation, so it cannot be resumed.
    pub persist_session: Option<bool>,
    /// When Claude has to ask. Without it settings of the user or of the computer decide, and they may
    /// choose [`Auto`](PermissionMode::Auto), which asks about little. An application that wants to
    /// decide everything itself sets [`Default`](PermissionMode::Default).
    pub permission_mode: Option<PermissionMode>,
    /// Whether [`Event::Permission`](crate::Event::Permission) is read. Otherwise what needs a
    /// permission is denied. What needs one depends on [`permission_mode`](Self::permission_mode).
    #[serde(skip)]
    pub asks_permission: bool,
    /// Whether [`Event::Elicitation`](crate::Event::Elicitation) is read. Otherwise forms of MCP
    /// servers are declined.
    #[serde(skip)]
    pub asks_input: bool,
    /// Tools that need no permission. A tool of this program is `mcp__host__{name}`.
    pub allowed_tools: Vec<String>,
    /// Tools Claude does not get.
    pub disallowed_tools: Vec<String>,
    /// The only tools of Claude Code that Claude gets, an empty list means none.
    #[serde(rename = "tools")]
    pub builtin_tools: Option<Vec<String>>,
    /// Functions of this program for Claude.
    #[serde(skip)]
    pub tools: Vec<Tool>,
    /// The most turns Claude may take for one message.
    pub max_turns: Option<u32>,
    /// The most the conversation may cost.
    pub max_budget_usd: Option<f64>,
    /// Whether the text comes in pieces too, as [`Message::Stream`](crate::Message::Stream).
    pub include_partial_messages: bool,
    /// Whether files are backed up, so that [`Session::rewind_files`](crate::Session::rewind_files)
    /// can return them.
    pub enable_file_checkpointing: bool,
    /// Whose settings are read, all of them by default. Those of a project may run commands, so an
    /// empty list is for folders nobody trusts.
    pub setting_sources: Option<Vec<SettingSource>>,
    /// Whether MCP servers from settings are left out.
    pub strict_mcp_config: bool,
    /// Any other option of the SDK that is not a function, under its own name: `mcpServers`,
    /// `agents`, `env`, `continue`, `allowDangerouslySkipPermissions`…
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// How much Claude thinks.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(missing_docs, reason = "the names say it")]
pub enum Effort {
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

/// When Claude has to ask for a permission.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionMode {
    /// Before anything that may do harm.
    Default,
    /// Not before edits of files.
    AcceptEdits,
    /// Never. The SDK also wants `allowDangerouslySkipPermissions` in [`Options::other`].
    BypassPermissions,
    /// Claude only plans and changes nothing.
    Plan,
    /// Never, what is not allowed beforehand is denied.
    DontAsk,
    /// Another model decides and asks when it cannot.
    Auto,
}

/// A file with settings of Claude Code.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingSource {
    /// `~/.claude/settings.json`
    User,
    /// `.claude/settings.json` and `CLAUDE.md`
    Project,
    /// `.claude/settings.local.json`
    Local,
}

/// What Claude is told at the beginning.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SystemPrompt {
    /// Only this text.
    Custom(String),
    /// The prompt of Claude Code, with a text added to its end.
    ClaudeCode {
        /// The added text.
        append: Option<String>,
    },
}

impl Serialize for SystemPrompt {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Custom(text) => json!(text),
            Self::ClaudeCode { append: None } => {
                json!({ "type": "preset", "preset": "claude_code" })
            }
            Self::ClaudeCode { append } => {
                json!({ "type": "preset", "preset": "claude_code", "append": append })
            }
        }
        .serialize(serializer)
    }
}

impl Options {
    /// `Options` of the SDK. What is not set is left out, the SDK has its own defaults.
    pub(crate) fn to_json(&self) -> serde_json::Result<Map<String, Value>> {
        let mut options: Map<String, Value> =
            serde_json::to_value(self).and_then(serde_json::from_value)?;

        options.retain(|_, value| !value.is_null());

        Ok(options)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_set_is_left_to_the_sdk() {
        let options = Options::default().to_json().unwrap();

        assert_eq!(
            Value::Object(options),
            json!({
                "additionalDirectories": [],
                "allowedTools": [],
                "disallowedTools": [],
                "forkSession": false,
                "includePartialMessages": false,
                "enableFileCheckpointing": false,
                "strictMcpConfig": false,
            })
        );
    }

    #[test]
    fn everything_has_the_name_from_the_sdk() {
        let other = json!({ "agent": "reviewer", "model": "wins" });
        let options = Options {
            cwd: Some("/project".into()),
            additional_directories: vec!["/other".into()],
            model: Some("haiku".to_owned()),
            effort: Some(Effort::XHigh),
            system_prompt: Some(SystemPrompt::Custom("Be brief".to_owned())),
            resume: Some("id".to_owned()),
            fork_session: true,
            persist_session: Some(false),
            permission_mode: Some(PermissionMode::AcceptEdits),
            asks_permission: true,
            asks_input: true,
            allowed_tools: vec!["Read".to_owned()],
            disallowed_tools: vec!["Bash".to_owned()],
            builtin_tools: Some(vec![]),
            tools: vec![Tool::new("t", "", |_: Value| Ok(String::new()))],
            max_turns: Some(3),
            max_budget_usd: Some(0.5),
            include_partial_messages: true,
            enable_file_checkpointing: true,
            setting_sources: Some(vec![
                SettingSource::User,
                SettingSource::Project,
                SettingSource::Local,
            ]),
            strict_mcp_config: true,
            other: other.as_object().unwrap().clone(),
        };

        assert_eq!(
            Value::Object(options.to_json().unwrap()),
            json!({
                "cwd": "/project",
                "additionalDirectories": ["/other"],
                "model": "wins",
                "effort": "xhigh",
                "systemPrompt": "Be brief",
                "resume": "id",
                "forkSession": true,
                "persistSession": false,
                "permissionMode": "acceptEdits",
                "allowedTools": ["Read"],
                "disallowedTools": ["Bash"],
                "tools": [],
                "maxTurns": 3,
                "maxBudgetUsd": 0.5,
                "includePartialMessages": true,
                "enableFileCheckpointing": true,
                "settingSources": ["user", "project", "local"],
                "strictMcpConfig": true,
                "agent": "reviewer",
            })
        );
    }

    #[test]
    fn the_prompt_of_claude_code_may_be_extended() {
        let prompt = |append: Option<&str>| {
            json!(SystemPrompt::ClaudeCode {
                append: append.map(str::to_owned)
            })
        };

        assert_eq!(
            prompt(None),
            json!({ "type": "preset", "preset": "claude_code" })
        );
        assert_eq!(
            prompt(Some("More")),
            json!({ "type": "preset", "preset": "claude_code", "append": "More" })
        );
    }

    #[test]
    fn names_of_modes_are_those_of_the_sdk() {
        let modes = [
            PermissionMode::Default,
            PermissionMode::AcceptEdits,
            PermissionMode::BypassPermissions,
            PermissionMode::Plan,
            PermissionMode::DontAsk,
            PermissionMode::Auto,
        ];
        let efforts = [
            Effort::Low,
            Effort::Medium,
            Effort::High,
            Effort::XHigh,
            Effort::Max,
        ];

        assert_eq!(
            json!(modes),
            json!([
                "default",
                "acceptEdits",
                "bypassPermissions",
                "plan",
                "dontAsk",
                "auto"
            ])
        );
        assert_eq!(
            json!(efforts),
            json!(["low", "medium", "high", "xhigh", "max"])
        );
    }
}
