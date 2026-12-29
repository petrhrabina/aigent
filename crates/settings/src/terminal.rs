use std::{collections::HashMap, path::Path};

use serde::{Deserialize, Serialize};
use structdesc::FieldNames;

#[derive(FieldNames, Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "kebab-case")]
pub struct TerminalConfig {
    #[field_names(
        desc = "Set the terminal font family. If empty, it uses editor font family."
    )]
    pub font_family: String,
    #[field_names(
        desc = "Set the terminal font size, If 0, it uses editor font size."
    )]
    pub font_size: usize,
    #[field_names(
        desc = "Set the terminal line height, If 0, it uses editor line height"
    )]
    pub line_height: f64,

    #[field_names(skip)]
    pub profiles: HashMap<String, TerminalProfile>,
    #[field_names(skip)]
    pub default_profile: HashMap<String, String>,
}

#[derive(FieldNames, Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "kebab-case")]
pub struct TerminalProfile {
    #[field_names(desc = "Command to execute when launching terminal")]
    pub command: Option<String>,
    #[field_names(desc = "Arguments passed to command")]
    pub arguments: Option<Vec<String>>,
    #[field_names(desc = "Command to execute when launching terminal")]
    pub workdir: Option<std::path::PathBuf>,
    #[field_names(desc = "Arguments passed to command")]
    pub environment: Option<HashMap<String, String>>,
}

impl TerminalConfig {
    pub fn get_default_profile(&self) -> Option<rpc::terminal::TerminalProfile> {
        let profile = self.profiles.get(
            self.default_profile
                .get("macos")
                .unwrap_or(&String::from("default")),
        )?;
        Some(profile.to_launch("macos"))
    }
}

impl TerminalProfile {
    /// The profile as the proxy takes it, called `name`.
    pub fn to_launch(&self, name: &str) -> rpc::terminal::TerminalProfile {
        rpc::terminal::TerminalProfile {
            name: name.to_string(),
            command: self.command.clone(),
            arguments: self.arguments.clone(),
            workdir: self.workdir.as_deref().and_then(workdir_url),
            environment: self.environment.clone(),
        }
    }
}

/// The working folder of a profile as the URL the proxy takes. The settings name a path or a
/// `file` URL.
fn workdir_url(workdir: &Path) -> Option<url::Url> {
    if let Ok(url) = url::Url::from_file_path(workdir) {
        return Some(url);
    }
    match url::Url::parse(&workdir.to_string_lossy()) {
        Ok(url) => Some(url),
        Err(err) => {
            tracing::warn!(
                "the working folder {workdir:?} of the terminal profile is neither an \
                 absolute path nor a URL and is not used: {err}"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{TerminalConfig, TerminalProfile, workdir_url};

    #[test]
    fn the_default_profile_is_the_one_named_or_the_one_called_default() {
        let profile = |command: &str| TerminalProfile {
            command: Some(command.to_string()),
            ..Default::default()
        };
        let mut terminal = TerminalConfig::default();
        let command = |terminal: &TerminalConfig| {
            terminal
                .get_default_profile()
                .map(|profile| profile.command)
        };
        assert_eq!(command(&terminal), None, "there are no profiles");
        terminal.profiles.insert("default".into(), profile("sh"));
        terminal.profiles.insert("mine".into(), profile("fish"));
        assert_eq!(command(&terminal), Some(Some("sh".to_string())));
        terminal
            .default_profile
            .insert("macos".into(), "mine".into());
        assert_eq!(command(&terminal), Some(Some("fish".to_string())));
    }

    /// The default settings show a plain path, which was taken for a broken URL.
    #[test]
    fn a_working_folder_is_a_path_or_a_url() {
        let url = |workdir: &str| workdir_url(Path::new(workdir)).map(String::from);
        assert_eq!(url("/home/user").as_deref(), Some("file:///home/user"));
        assert_eq!(
            url("file:///home/user").as_deref(),
            Some("file:///home/user")
        );
        assert_eq!(url("home/user"), None);
    }
}
