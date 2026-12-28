use std::collections::BTreeMap;

use ::agent::AgentCommand;
use serde::{Deserialize, Serialize};
use structdesc::FieldNames;

/// The program the Agent panel runs when the settings name none.
pub(crate) const DEFAULT_AGENT_COMMAND: &str = "claude-agent-acp";

/// The settings of the Agent panel: the program that speaks the Agent Client Protocol.
#[derive(FieldNames, Debug, Clone, Deserialize, Serialize, Default, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub struct AgentConfig {
    #[field_names(
        desc = "What runs the agent of the Agent panel: \"bridge\" is the bridge of Builders (bridge.command), \"acp\" the program of agent.command. Empty takes the bridge when it is set up. A change takes effect in a new window."
    )]
    #[serde(default)]
    pub backend: String,
    #[field_names(
        desc = "The program the Agent panel starts: an ACP agent, such as the claude-agent-acp adapter. A name is looked up in PATH, a path may start with ~. Its arguments and environment are agent.args and agent.env in the settings file. A change takes effect when the agent is started again."
    )]
    pub command: String,
    /// The arguments of the program.
    #[field_names(skip)]
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment variables for the program, added to those of the editor.
    #[field_names(skip)]
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl AgentConfig {
    /// Whether the bridge runs the agent; `is_set_up` says that there is one.
    pub fn uses_bridge(&self, is_set_up: bool) -> bool {
        match self.backend.trim() {
            "bridge" => true,
            "acp" => false,
            other => {
                if !other.is_empty() {
                    tracing::warn!("agent.backend `{other}` is not known");
                }
                is_set_up
            }
        }
    }

    /// The command to start the agent with. An empty `command` is the default program. A `~`
    /// in the program stays: the proxy expands it.
    pub fn agent_command(&self) -> AgentCommand {
        let program = match self.command.trim() {
            "" => DEFAULT_AGENT_COMMAND,
            program => program,
        };
        let mut command = AgentCommand::new(program).args(self.args.iter().cloned());
        command.env = self
            .env
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        command
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{AgentConfig, DEFAULT_AGENT_COMMAND};
    use crate::{DEFAULT_CONFIG, LapceConfig};

    /// The settings with `text` as the user's settings file.
    fn config_with(text: &str) -> AgentConfig {
        let config: LapceConfig = config::Config::builder()
            .add_source(DEFAULT_CONFIG.clone())
            .add_source(config::File::from_str(text, config::FileFormat::Toml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        config.agent
    }

    #[test]
    fn the_default_agent_is_the_claude_adapter_with_no_arguments() {
        let config = config_with("");
        assert_eq!(config.command, DEFAULT_AGENT_COMMAND);
        assert_eq!(config.command, "claude-agent-acp");
        assert!(
            config.args.is_empty() && config.env.is_empty(),
            "{config:?}"
        );
        let command = config.agent_command();
        assert_eq!(command.program, PathBuf::from("claude-agent-acp"));
        assert!(command.args.is_empty() && command.env.is_empty());
        assert_eq!(command.cwd, None, "the proxy runs it in the workspace");
    }

    #[test]
    fn the_command_its_arguments_and_environment_come_from_the_settings() {
        let config = config_with(
            r#"
            [agent]
            command = " ~/bin/my-agent "
            args = ["--acp", "two words"]

            [agent.env]
            MY_AGENT_KEY = "Secret Value"
            path_like = "/a:/b"
            "#,
        );
        let command = config.agent_command();
        assert_eq!(
            command.program,
            PathBuf::from("~/bin/my-agent"),
            "trimmed, and the tilde is left for the proxy"
        );
        assert_eq!(command.args, ["--acp", "two words"]);
        assert_eq!(
            command.env,
            [
                ("MY_AGENT_KEY".to_string(), "Secret Value".to_string()),
                ("path_like".to_string(), "/a:/b".to_string()),
            ],
            "the names keep their case"
        );
    }

    #[test]
    fn an_empty_command_is_the_default_program() {
        let config = config_with("[agent]\ncommand = \"\"\nargs = [\"--x\"]");
        let command = config.agent_command();
        assert_eq!(command.program, PathBuf::from(DEFAULT_AGENT_COMMAND));
        assert_eq!(command.args, ["--x"]);
    }

    #[test]
    fn the_bridge_runs_the_agent_when_it_is_set_up_or_chosen() {
        let uses_bridge = |backend: &str, is_set_up: bool| {
            config_with(&format!("[agent]\nbackend = \"{backend}\""))
                .uses_bridge(is_set_up)
        };
        assert!(!config_with("").uses_bridge(false));
        assert!(config_with("").uses_bridge(true));
        assert!(uses_bridge("bridge", false));
        assert!(!uses_bridge("acp", true));
        assert!(uses_bridge("nonsense", true));
    }

    #[test]
    fn the_settings_tab_lists_the_fields_with_descriptions() {
        assert_eq!(AgentConfig::FIELDS, ["backend", "command"]);
        assert_eq!(AgentConfig::DESCS.len(), 2);
        assert!(AgentConfig::DESCS[1].contains("ACP"));
    }
}
