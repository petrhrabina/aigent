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
    /// The command to start the agent with. An empty `command` is the default program. A `~`
    /// in the program stays: the proxy expands it, as the home directory of a remote workspace
    /// is the remote machine's.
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
    fn the_settings_tab_lists_the_command_with_a_description() {
        assert_eq!(AgentConfig::FIELDS, ["command"]);
        assert_eq!(AgentConfig::DESCS.len(), 1);
        assert!(AgentConfig::DESCS[0].contains("ACP"));
    }
}
