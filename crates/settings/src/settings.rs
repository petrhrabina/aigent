use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use itertools::Itertools;
use once_cell::sync::Lazy;
use paths::Directory;
use serde::Deserialize;

use self::{
    core::CoreConfig,
    editor::{EditorConfig, SCALE_OR_SIZE_LIMIT},
    terminal::TerminalConfig,
    ui::UIConfig,
};
use app_types::workspace::LapceWorkspace;

pub mod core;
pub mod editor;
pub mod terminal;
pub mod ui;
pub mod watcher;

const DEFAULT_SETTINGS: &str = include_str!("../../../defaults/settings.toml");

static DEFAULT_CONFIG: Lazy<config::Config> = Lazy::new(LapceConfig::default_config);

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub struct LapceConfig {
    pub core: CoreConfig,
    pub ui: UIConfig,
    pub editor: EditorConfig,
    pub terminal: TerminalConfig,
    #[serde(flatten)]
    pub plugins: HashMap<String, HashMap<String, serde_json::Value>>,
}

impl LapceConfig {
    /// The default settings with those of the user over them, and with those of `workspace` over
    /// both.
    pub fn load(workspace: &LapceWorkspace) -> Self {
        let of_workspace = workspace
            .path
            .as_ref()
            .map(|path| path.join("./.lapce/settings.toml"));
        Self::of_files(Self::settings_file().into_iter().chain(of_workspace))
    }

    /// The default settings with those of `files` over them, a later one over those before it.
    fn of_files(files: impl IntoIterator<Item = PathBuf>) -> Self {
        files
            .into_iter()
            .fold(DEFAULT_CONFIG.clone(), |config, path| {
                Self::add_settings_file(config, &path)
            })
            .try_deserialize()
            .unwrap_or_else(|error| {
                tracing::warn!(
                    "the settings are not understood, the defaults are used: {error}"
                );
                DEFAULT_CONFIG.clone().try_deserialize().expect("Failed to deserialize default config, this likely indicates a missing or misnamed field in settings.toml")
            })
    }

    /// `config` with the settings of the file at `path` over it, if there is one.
    fn add_settings_file(config: config::Config, path: &Path) -> config::Config {
        config::Config::builder()
            .add_source(config.clone())
            .add_source(config::File::from(path).required(false))
            .build()
            .unwrap_or_else(|err| {
                tracing::warn!(
                    "the settings in {path:?} could not be read and are left out: {}",
                    toml_error(&err)
                );
                config
            })
    }

    fn default_config() -> config::Config {
        config::Config::builder()
            .add_source(config::File::from_str(
                DEFAULT_SETTINGS,
                config::FileFormat::Toml,
            ))
            .build()
            .unwrap()
    }

    pub fn settings_file() -> Option<PathBuf> {
        let path = match Directory::settings_path() {
            Ok(path) => path,
            Err(err) => {
                tracing::error!("there is no file of settings: {err}");
                return None;
            }
        };

        if !path.exists()
            && let Err(err) = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)
        {
            tracing::warn!("the file {path:?} could not be created: {err}");
        }

        Some(path)
    }

    pub fn terminal_font_family(&self) -> &str {
        if self.terminal.font_family.is_empty() {
            self.editor.font_family.as_str()
        } else {
            self.terminal.font_family.as_str()
        }
    }

    pub fn terminal_font_size(&self) -> usize {
        if self.terminal.font_size > 0 {
            self.terminal.font_size
        } else {
            self.editor.font_size()
        }
    }

    pub fn terminal_line_height(&self) -> usize {
        let font_size = self.terminal_font_size();

        if self.terminal.line_height > 0.0 {
            let line_height = if self.terminal.line_height < SCALE_OR_SIZE_LIMIT {
                self.terminal.line_height * font_size as f64
            } else {
                self.terminal.line_height
            };

            // Prevent overlapping lines
            (line_height.round() as usize).max(font_size)
        } else {
            self.editor.line_height()
        }
    }

    pub fn reset_setting(parent: &str, key: &str) -> Option<()> {
        Self::edit_settings_file(&Self::settings_file()?, parent, |table| {
            table.remove(key);
        })
    }

    /// Changes the table `parent` of the settings file at `path` with `edit`, making the table
    /// if it is not there. `None`, which is logged, when the file could not be changed.
    fn edit_settings_file(
        path: &Path,
        parent: &str,
        edit: impl FnOnce(&mut toml_edit::Table),
    ) -> Option<()> {
        let mut main_table = toml_document(path)?;

        // Find the container table
        let mut table = main_table.as_table_mut();
        for key in parent.split('.') {
            let item = table
                .entry(key)
                .or_insert(toml_edit::Item::Table(toml_edit::Table::default()));
            let Some(inner) = item.as_table_mut() else {
                tracing::warn!(
                    "a setting is not saved: {key:?} of {parent:?} is not a table \
                     in {path:?}"
                );
                return None;
            };
            table = inner;
        }

        edit(table);

        // Store
        if let Err(err) = std::fs::write(path, main_table.to_string()) {
            tracing::warn!("the settings could not be saved to {path:?}: {err}");
            return None;
        }

        Some(())
    }

    /// Update the config file with the given edit.  
    /// This should be called whenever the configuration is changed, so that it is persisted.
    pub fn update_file(
        parent: &str,
        key: &str,
        value: toml_edit::Value,
    ) -> Option<()> {
        // TODO: This is a hack to fix the fact that terminal default profile is saved in a
        // different manner than other fields: as terminal.default-profile.macos.
        // It would be better to not need a special hack.
        let (parent, key) = if parent == "terminal" && key == "default-profile" {
            ("terminal.default-profile", "macos")
        } else {
            (parent, key)
        };

        Self::edit_settings_file(&Self::settings_file()?, parent, |table| {
            table.insert(key, toml_edit::Item::Value(value));
        })
    }
}

/// The TOML file at `path`, to change and write back. `None`, which is logged, when it is there
/// and cannot be read or is not TOML: writing it then would lose what the person has in it.
fn toml_document(path: &Path) -> Option<toml_edit::Document> {
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => {
            tracing::warn!("{path:?} could not be read and is not changed: {err}");
            return None;
        }
    };
    match content.parse() {
        Ok(document) => Some(document),
        Err(err) => {
            tracing::warn!(
                "{path:?} is not valid TOML and is not changed: {}",
                toml_error(&err)
            );
            None
        }
    }
}

/// Where and what a TOML error is, on one line and without the text of the file, which it
/// quotes: the settings may hold secrets.
fn toml_error(err: &dyn std::fmt::Display) -> String {
    err.to_string()
        .lines()
        .filter(|line| {
            let quoted =
                line.trim_start_matches(|c: char| c == ' ' || c.is_ascii_digit());
            !quoted.starts_with('|')
        })
        .join(": ")
}

#[cfg(test)]
mod file_tests {
    use super::*;
    use crate::editor::RenderWhitespace;

    fn file(name: &str, content: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "aigent-settings-{}-{name}.toml",
            std::process::id()
        ));
        std::fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn a_settings_file_lies_over_the_defaults() {
        let load = |name: &str, content: &str| {
            let path = file(name, content);
            let config = LapceConfig::of_files([path.clone()]);
            std::fs::remove_file(path).unwrap();
            config
        };
        let config = load(
            "over",
            "[editor]\nrender-whitespace = \"trailing\"\n[a-plugin]\nkey = 1\n",
        );
        assert_eq!(config.editor.render_whitespace, RenderWhitespace::Trailing);
        assert_eq!(config.editor.font_family, "Fira Code");
        assert_eq!(config.plugins["a-plugin"]["key"], 1);
        for (name, content) in [
            ("no-toml", "[editor\n"),
            (
                "other-type",
                "[editor]\nfont-family = \"x\"\nsmart-tab = \"x\"\n",
            ),
        ] {
            assert_eq!(load(name, content).editor.font_family, "Fira Code");
        }
    }

    /// A file with a mistake in it was replaced by one that had only the changed setting.
    #[test]
    fn a_settings_file_that_is_not_toml_is_not_overwritten() {
        let written = "[core]\nauto-reload-plugin = yes\n";
        let path = file("broken", written);
        let changed = LapceConfig::edit_settings_file(&path, "core", |table| {
            table.insert("auto-reload-plugin", toml_edit::value(false));
        });
        assert_eq!(changed, None);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), written);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_setting_is_written_beside_the_others() {
        let path = file("valid", "[core]\nauto-reload-plugin = true\n");
        let changed = LapceConfig::edit_settings_file(&path, "ui.font", |table| {
            table.insert("size", toml_edit::value(3));
        });
        assert_eq!(changed, Some(()));
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("auto-reload-plugin = true"), "{content}");
        assert!(content.contains("size = 3"), "{content}");
        std::fs::remove_file(path).unwrap();
    }

    /// Set for the child of [`a_changed_setting_is_in_the_file_of_the_home_folder`].
    const CHILD: &str = "LAPCE_TEST_SETTINGS_CHILD";

    #[test]
    #[ignore = "run in a child process"]
    fn settings_are_changed_in_the_home_folder() {
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        for (parent, key, value) in [
            ("core", "default-profile", "a"),
            ("terminal", "font-family", "b"),
            ("terminal", "default-profile", "c"),
        ] {
            let changed = LapceConfig::update_file(parent, key, value.into());
            assert_eq!(changed, Some(()), "{parent}.{key}");
        }
        let file = LapceConfig::settings_file().unwrap();
        let content = std::fs::read_to_string(file).unwrap();
        let written: toml::Table = toml::from_str(&content).unwrap();
        let expected: toml::Table = toml::from_str(
            "core.default-profile = \"a\"\n\
             terminal.font-family = \"b\"\n\
             terminal.default-profile.macos = \"c\"\n",
        )
        .unwrap();
        assert_eq!(written, expected);

        // They are loaded from there, and those of the open folder lie over them.
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join(".lapce")).unwrap();
        let path = folder.path().join(".lapce/settings.toml");
        std::fs::write(path, "terminal.font-size = 20\n").unwrap();
        let config = LapceConfig::load(&LapceWorkspace {
            path: Some(folder.path().to_path_buf()),
        });
        assert_eq!(config.terminal.font_family, "b");
        assert_eq!(config.terminal.font_size, 20);
        assert_eq!(config.editor.font_family, "Fira Code");
    }

    /// In a child, as the home folder is one for the whole process.
    #[test]
    fn a_changed_setting_is_in_the_file_of_the_home_folder() {
        let home = tempfile::tempdir().unwrap();
        let name = "file_tests::settings_are_changed_in_the_home_folder";
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--ignored", "--nocapture"])
            .env("AIGENT_HOME", home.path())
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn a_toml_error_does_not_quote_the_file() {
        let err = "a = 1\ntoken = secret\n"
            .parse::<toml_edit::Document>()
            .unwrap_err();
        let said = toml_error(&err);
        assert!(said.contains("line 2"), "{said}");
        assert!(!said.contains("secret"), "{said}");
        assert!(!said.contains('\n'), "{said}");
    }
}

#[cfg(test)]
mod schema_tests {
    use std::collections::BTreeSet;

    use super::DEFAULT_SETTINGS;

    /// An editor that checks the settings by the schema calls what is not in it a mistake.
    #[test]
    fn the_schema_has_the_settings_there_are() {
        let schema: serde_json::Value = serde_json::from_str(include_str!(
            "../../../extra/schemas/settings.json"
        ))
        .unwrap();
        let settings: toml::Table = toml::from_str(DEFAULT_SETTINGS).unwrap();
        for (section, settings) in &settings {
            let settings = settings.as_table().unwrap();
            let properties = &schema["definitions"]["Settings"]["properties"];
            let definition = properties[section]["$ref"]
                .as_str()
                .unwrap_or_else(|| panic!("the schema has no [{section}]"))
                .trim_start_matches("#/definitions/");
            let in_schema: BTreeSet<&str> =
                schema["definitions"][definition]["properties"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .collect();
            let there_are: BTreeSet<&str> =
                settings.keys().map(String::as_str).collect();
            assert_eq!(in_schema, there_are, "[{section}]");
        }
    }
}
