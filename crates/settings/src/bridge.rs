use std::collections::BTreeMap;

use ::bridge::Command;
use serde::{Deserialize, Serialize};
use structdesc::FieldNames;

/// The settings of the bridge: the program that does what Aigent cannot do in Rust.
#[derive(FieldNames, Debug, Clone, Deserialize, Serialize, Default, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub struct BridgeConfig {
    #[field_names(
        desc = "The program that runs the bridge of Builders, such as bun. Empty means that the bridge is not set up. A name is looked up in PATH, a path may start with ~. Its arguments and environment are bridge.args and bridge.env in the settings file. A change takes effect when the bridge is started again."
    )]
    pub command: String,
    /// The arguments of the program. One may start with `~`.
    #[field_names(skip)]
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment variables for the program, added to those of the editor.
    #[field_names(skip)]
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl BridgeConfig {
    /// The command to start the bridge with, `None` when it is not set up. A `~` stays: the
    /// proxy expands it.
    pub fn bridge_command(&self) -> Option<Command> {
        let program = self.command.trim();
        if program.is_empty() {
            return None;
        }
        let mut command = Command::new(program).args(self.args.iter().cloned());
        command.env = self
            .env
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        Some(command)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::BridgeConfig;
    use crate::{DEFAULT_CONFIG, LapceConfig};

    /// The settings with `text` as the user's settings file.
    fn config_with(text: &str) -> BridgeConfig {
        let config: LapceConfig = config::Config::builder()
            .add_source(DEFAULT_CONFIG.clone())
            .add_source(config::File::from_str(text, config::FileFormat::Toml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        config.bridge
    }

    #[test]
    fn the_bridge_is_not_set_up_by_default() {
        assert_eq!(config_with("").bridge_command(), None);
        let blank = config_with("[bridge]\ncommand = \" \"\nargs = [\"--x\"]");
        assert_eq!(blank.bridge_command(), None);
    }

    /// Older versions had them for another way to the agent.
    #[test]
    fn the_settings_of_an_agent_are_ignored() {
        let config = config_with(
            r#"
            [agent]
            backend = "acp"
            command = "claude-agent-acp"
            args = ["--x"]

            [agent.env]
            KEY = "VALUE"

            [bridge]
            command = "bun"
            "#,
        );
        let command = config.bridge_command().unwrap();
        assert_eq!(command.program, PathBuf::from("bun"));
        assert!(command.args.is_empty() && command.env.is_empty());
    }

    #[test]
    fn the_command_its_arguments_and_environment_come_from_the_settings() {
        let config = config_with(
            r#"
            [bridge]
            command = " bun "
            args = ["~/builders/main.ts", "two words"]

            [bridge.env]
            BRIDGE_KEY = "Secret Value"
            "#,
        );
        let command = config.bridge_command().unwrap();
        assert_eq!(command.program, PathBuf::from("bun"));
        assert_eq!(
            command.args,
            ["~/builders/main.ts", "two words"],
            "the tilde is left for the proxy"
        );
        assert_eq!(
            command.env,
            [("BRIDGE_KEY".to_string(), "Secret Value".to_string())]
        );
        assert_eq!(command.cwd, None, "the proxy runs it in the workspace");
    }
}
