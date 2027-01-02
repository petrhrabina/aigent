//! What the user has set: the settings of `settings.toml` over the default ones, and the keys of
//! `keymap.toml`. How they are written: `docs/products/settings.md`.
//!
//! [`Preferences`] is what holds now, a change goes to it. It has the files from [`Files`], which is
//! [`LocalFiles`] in the application.
//!
//! A mistake in a file never takes the rest with it. It becomes a [`Problem`] with its line, and in
//! its place stays what was there before.

#![deny(missing_docs)]

mod color;
mod edit;
mod error;
mod files;
mod keys;
mod local;
mod model;
mod plain;
mod preferences;
mod presets;
mod profiles;
mod read;
mod table;

use std::fmt;

pub use color::Color;
pub use edit::changed;
pub use error::Error;
pub use files::{File, Files};
pub use keys::{KeyRow, default_keys};
pub use local::{LocalFiles, Places};
pub use model::{
    ClaudeSettings, EditorSettings, FileSettings, PluginSettings, Settings,
    TerminalSettings, ThemeChoice, WindowSettings,
};
pub use preferences::{Event, Preferences};
pub use presets::{PRESET_MODES, Preset, SystemText};
pub use profiles::Profile;
pub use table::{Kind, SETTINGS, Setting};

/// What is wrong in a file. It never has a value from the file in it, that can be private.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// From one, `None` when it is about the whole file.
    pub line: Option<usize>,
    /// What the user has to know to mend it.
    pub message: String,
}

impl Problem {
    /// One about the whole file.
    pub fn whole(message: impl Into<String>) -> Self {
        Self {
            line: None,
            message: message.into(),
        }
    }

    /// One about a line, from one.
    pub fn at(line: usize, message: impl Into<String>) -> Self {
        Self {
            line: Some(line),
            message: message.into(),
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(formatter, "line {line}: {}", self.message),
            None => formatter.write_str(&self.message),
        }
    }
}

/// Both files as they were read the last time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Configuration {
    /// The settings, those that are not in the file by their defaults.
    pub settings: Settings,
    /// What is wrong in the file of the settings.
    pub settings_problems: Vec<Problem>,
    /// Those of the user, which come over the default ones.
    pub keys: Vec<KeyRow>,
    /// What is wrong in the file of the keys.
    pub keys_problems: Vec<Problem>,
    /// The file of the keys is broken, so they are of its last good text.
    pub are_keys_old: bool,
}

impl Configuration {
    /// The next state after this one. A file that cannot be read has an error in place of its text, one
    /// that is not there has an empty text.
    #[must_use]
    pub fn next(
        &self,
        settings: Result<&str, String>,
        keys: Result<&str, String>,
    ) -> Self {
        let (settings, settings_problems) = match settings {
            Ok(text) => self.settings.read(text),
            Err(error) => (self.settings.clone(), vec![Problem::whole(error)]),
        };
        let keys = keys.map_err(Problem::whole).and_then(keys::read);
        let are_keys_old = keys.is_err();
        let (keys, keys_problems) = match keys {
            Ok(read) => read,
            Err(problem) => (self.keys.clone(), vec![problem]),
        };
        Self {
            settings,
            settings_problems,
            keys,
            keys_problems,
            are_keys_old,
        }
    }
}

/// The line of the byte `at`, from one.
fn line_of(text: &str, at: usize) -> usize {
    let before = text.as_bytes().iter().take(at);
    before.filter(|byte| **byte == b'\n').count() + 1
}

/// What the parser says, on one line.
fn syntax(text: &str, error: &toml_edit::TomlError) -> Problem {
    let message = error.message().trim().replace('\n', ", ");
    let line = error.span().map(|span| line_of(text, span.start));
    Problem { line, message }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_file_keeps_what_was_there() {
        let keys = "[[keys]]\nkey = \"cmd-b\"\naction = \"a::B\"\n";
        let first =
            Configuration::default().next(Ok("editor.wrap = true"), Ok(keys));
        assert!(first.settings.editor.wrap);
        assert_eq!(first.keys.len(), 1);
        assert!(
            first.settings_problems.is_empty() && first.keys_problems.is_empty()
        );

        let broken = first.next(Ok("[editor\nwrap = 1"), Ok("[[keys]]\nkey ="));
        assert_eq!(broken.settings, first.settings);
        assert_eq!(broken.settings_problems[0].line, Some(1));
        assert_eq!(broken.keys, first.keys);
        assert_eq!(broken.keys_problems[0].line, Some(2));

        let unreadable =
            first.next(Err("no way in".into()), Err("no way in".into()));
        assert_eq!(unreadable.settings, first.settings);
        assert_eq!(unreadable.keys, first.keys);
        assert_eq!(unreadable.settings_problems[0].to_string(), "no way in");

        // Without the files all is as at the first start.
        assert_eq!(first.next(Ok(""), Ok("")), Configuration::default());
    }

    #[test]
    fn a_problem_does_not_quote_the_file() {
        let read =
            Configuration::default().next(Ok("a = 1\nkey = sesame\n"), Ok(""));
        let told = format!("{:?}", read.settings_problems);
        assert!(
            told.contains("Some(2)") && !told.contains("sesame"),
            "{told}"
        );
    }
}
