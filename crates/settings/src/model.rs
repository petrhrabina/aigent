//! The settings with their types. Their defaults are in `defaults/settings.toml`.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Color, Preset, Profile, plain};

/// The font of the system, by the name that the kit has for it.
const SYSTEM_FONT: &str = ".SystemUIFont";

/// How many colours a program chooses from by a name.
pub(crate) const PALETTE: usize = 16;

/// Smaller letters would only make a terminal of thousands of columns.
const SMALLEST_FONT: f64 = 4.;

/// All settings, by the sections of the file. What each does is in [`crate::SETTINGS`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// `[window]`
    pub window: WindowSettings,
    /// `[editor]`
    pub editor: EditorSettings,
    /// `[terminal]`
    pub terminal: TerminalSettings,
    /// `[files]`
    pub files: FileSettings,
    /// `[claude]`
    pub claude: ClaudeSettings,
    /// `[plugins]`
    pub plugins: PluginSettings,
}

/// The look of the window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowSettings {
    /// Which of the two themes is on.
    pub theme: ThemeChoice,
    /// The name of the dark one.
    pub dark_theme: String,
    /// The name of the light one.
    pub light_theme: String,
    font_family: String,
    font_size: f64,
    /// The size of everything is multiplied by it.
    pub zoom: f64,
}

/// When the window is dark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeChoice {
    /// Always.
    Dark,
    /// Never.
    Light,
    /// As the system has it now.
    System,
}

/// How a file is shown and written.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a switch of the user, any of them goes with any other"
)]
pub struct EditorSettings {
    font_family: String,
    font_size: f64,
    /// Times the size of the letters.
    pub line_height: f64,
    /// How many columns the character of a tab takes.
    pub tab_width: usize,
    /// A long line goes on in the next row.
    pub wrap: bool,
    /// Spaces and tabs are drawn.
    pub show_whitespace: bool,
    /// Lines are drawn down from each indentation.
    pub indent_guides: bool,
    /// The numbers are beside the lines.
    pub line_numbers: bool,
    /// The last line can be scrolled to the top.
    pub scroll_beyond_last_line: bool,
    /// A bracket or a quote brings the other one.
    pub close_brackets: bool,
    /// The language server formats the file before each save.
    pub format_on_save: bool,
    /// In milliseconds, zero is never.
    pub autosave_delay: u64,
}

/// The terminals.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerminalSettings {
    font_family: String,
    font_size: f64,
    /// Times the height of the font.
    pub line_height: f64,
    padding: f64,
    /// Whether the cursor blinks, unless the program says otherwise.
    pub cursor_blink: bool,
    /// The mouse is hidden by a letter until it moves.
    pub hide_mouse_while_typing: bool,
    /// A click into the command that is being written moves the cursor there.
    pub click_moves_cursor: bool,
    /// How many lines the history has.
    pub scrollback: usize,
    /// A command or a task that ran at least so long tells of its end where the user is not looking.
    /// Zero is never.
    pub notify_after_seconds: u64,
    /// The colour of a text.
    pub foreground: Color,
    /// What is behind it.
    pub background: Color,
    /// That of a bold text which has none of its own.
    pub bold_color: Color,
    /// That of the cursor.
    pub cursor_color: Color,
    /// That of the character under the cursor.
    pub cursor_text: Color,
    /// That of a selected text.
    pub selection_foreground: Color,
    /// What is behind a selected text.
    pub selection_background: Color,
    /// That of the line between two terminals.
    pub split_color: Color,
    /// The eight colours that programs choose from, and their bright forms.
    pub palette: [Color; PALETTE],
    /// Empty is the login shell of the user.
    pub shell: String,
    /// What the shell is started with. Without a shell they are not used.
    pub shell_arguments: Vec<String>,
}

/// The lists of files and the search.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileSettings {
    /// Patterns as in `.gitignore`.
    pub left_out: Vec<String>,
}

/// Claude Code.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClaudeSettings {
    /// Empty is the one that is found.
    pub program: String,
    /// The name of the one that new threads start with, empty is none.
    pub default_preset: String,
    /// Those of the user in their order. While there are none, threads are of the usual folder of Claude Code.
    pub profiles: Vec<Profile>,
    /// Those of the user in their order, the default ones while there are none of theirs.
    pub presets: Vec<Preset>,
}

impl ClaudeSettings {
    /// What a new thread starts with.
    #[must_use]
    pub fn preset_of_new(&self) -> Option<&Preset> {
        let name = self.default_preset.trim();
        self.presets.iter().find(|it| it.name == name)
    }

    /// Those that are offered to a thread of the profile with this name. Without such a profile it is all of
    /// them.
    #[must_use]
    pub fn presets_of(&self, profile: &str) -> Vec<Preset> {
        let offered = self.profile(profile).and_then(|it| it.presets.as_ref());
        let presets = self.presets.iter();
        let presets = presets
            .filter(|it| offered.is_none_or(|offered| offered.contains(&it.name)));
        presets.cloned().collect()
    }

    /// What a new thread of the profile with this name starts with.
    #[must_use]
    pub fn preset_of_new_in(&self, profile: &str) -> Option<&Preset> {
        let profile = self.profile(profile);
        let own = profile.and_then(|it| it.default_preset.as_ref());
        let name = own.unwrap_or(&self.default_preset).trim();
        let offered = profile.and_then(|it| it.presets.as_ref());
        let is_offered =
            offered.is_none_or(|offered| offered.iter().any(|it| it == name));
        let mut presets = self.presets.iter().filter(|_| is_offered);
        presets.find(|it| it.name == name)
    }

    fn profile(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|it| it.name == name)
    }

    /// Forgets the preset of new threads when it is not there. It is a mistake only of somebody who has
    /// chosen it: the default one is among the default presets, those of the user need not have it.
    pub(crate) fn settle(&mut self, is_chosen: bool) -> Result<(), String> {
        if self.default_preset.trim().is_empty() || self.preset_of_new().is_some() {
            return Ok(());
        }
        self.default_preset.clear();
        if is_chosen {
            return Err(format!(
                "{DEFAULT_PRESET} names no preset that can be used"
            ));
        }
        Ok(())
    }
}

/// The setting that names one of the others.
pub(crate) const DEFAULT_PRESET: &str = "claude.default_preset";

/// The plugins, which start the language servers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginSettings {
    /// Of the repository that they are installed from. Empty installs nothing.
    pub folder: String,
}

/// The default settings. The file is a part of the program, so a mistake in it is found by the tests.
pub(crate) static DEFAULTS: LazyLock<Settings> = LazyLock::new(|| {
    let values = plain::values(include_str!("../../../defaults/settings.toml"));
    let values = values.expect("the default settings are TOML");
    serde_json::from_value(values).expect("the default settings are whole")
});

impl Default for Settings {
    fn default() -> Self {
        DEFAULTS.clone()
    }
}

impl Settings {
    /// All of them by their sections, as they are in the file.
    ///
    /// # Panics
    ///
    /// Never, all of them can be written as JSON.
    #[must_use]
    pub fn values(&self) -> Value {
        serde_json::to_value(self).expect("the settings are plain data")
    }

    /// The same settings with one of them changed, `None` is its default. An error says what the value
    /// has to be.
    ///
    /// # Errors
    ///
    /// What the value has to be, or that there is no such setting.
    pub fn with(&self, key: &str, value: Option<&Value>) -> Result<Self, String> {
        let setting = crate::Setting::find(key)
            .ok_or_else(|| format!("there is no setting {key}"))?;
        let is_chosen = value.is_some();
        let value = value.cloned().unwrap_or_else(|| setting.default_value());
        setting.check(&value)?;
        let mut values = self.values();
        setting.put(&mut values, value);
        let mut settings: Self =
            serde_json::from_value(values).map_err(|error| error.to_string())?;
        if key == DEFAULT_PRESET {
            settings.claude.settle(is_chosen)?;
        }
        Ok(settings)
    }

    /// The keys of those that are not as by default.
    pub fn different(&self) -> impl Iterator<Item = &'static str> + use<> {
        let values = self.values();
        let settings = crate::SETTINGS.iter();
        let different = settings.filter(move |it| {
            !it.is_default(it.value(&values).unwrap_or(&Value::Null))
        });
        different.map(|it| it.key)
    }

    /// The family and the size of the letters of the window.
    #[must_use]
    pub fn window_font(&self) -> (&str, f32) {
        let WindowSettings {
            font_family: family,
            font_size: size,
            ..
        } = &self.window;
        (or(family, SYSTEM_FONT), self.zoomed(*size))
    }

    /// The family and the size of the letters of the editor.
    #[must_use]
    pub fn editor_font(&self) -> (&str, f32) {
        let own = &self.editor.font_family;
        let family = or(own, &DEFAULTS.editor.font_family);
        (family, self.zoomed(self.editor.font_size))
    }

    /// Without its own it has the font of the editor.
    #[must_use]
    pub fn terminal_font(&self) -> (&str, f32) {
        let (family, _) = self.editor_font();
        let size = match self.terminal.font_size {
            0. => self.editor.font_size,
            size => size.max(SMALLEST_FONT),
        };
        (or(&self.terminal.font_family, family), self.zoomed(size))
    }

    /// The height of a line in the editor, by that of its letters.
    #[must_use]
    pub fn line_height(&self) -> f32 {
        narrow(self.editor.line_height)
    }

    /// The same in the terminal.
    #[must_use]
    pub fn terminal_line_height(&self) -> f32 {
        narrow(self.terminal.line_height)
    }

    /// The empty place around the cells of a terminal.
    #[must_use]
    pub fn terminal_padding(&self) -> f32 {
        narrow(self.terminal.padding)
    }

    fn zoomed(&self, size: f64) -> f32 {
        narrow(size * self.window.zoom)
    }
}

/// A size for drawing.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a size has a few digits, and the check of the settings gives it a limit"
)]
fn narrow(size: f64) -> f32 {
    size as f32
}

fn or<'a>(own: &'a str, other: &'a str) -> &'a str {
    match own.trim() {
        "" => other,
        own => own,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_font_that_is_not_set_is_that_of_the_editor_or_the_system() {
        let set = |settings: Settings, key: &str, value: Value| {
            settings.with(key, Some(&value)).unwrap()
        };
        let settings = Settings::default();
        assert_eq!(settings.window_font(), (SYSTEM_FONT, 16.));
        assert_eq!(settings.terminal_font(), ("Fira Code", 13.));
        let settings = set(settings, "terminal.font_family", json!(""));
        let settings = set(settings, "terminal.font_size", json!(0));
        assert_eq!(settings.terminal_font(), settings.editor_font());
        let settings = set(settings, "editor.font_family", json!("Monaco"));
        let settings = set(settings, "editor.font_size", json!(20));
        assert_eq!(settings.terminal_font(), ("Monaco", 20.));
        let settings = set(settings, "terminal.font_size", json!(10));
        let settings = set(settings, "window.zoom", json!(1.5));
        assert_eq!(settings.terminal_font(), ("Monaco", 15.));
        assert_eq!(settings.editor_font().1, 30.);
        assert_eq!(settings.window_font().1, 24.);
    }

    #[test]
    fn one_setting_is_changed_and_taken_back() {
        let settings = Settings::default();
        let wrapped = settings.with("editor.wrap", Some(&json!(true))).unwrap();
        assert!(wrapped.editor.wrap);
        assert_eq!(wrapped.different().collect::<Vec<_>>(), ["editor.wrap"]);
        assert_eq!(wrapped.with("editor.wrap", None).unwrap(), settings);
        assert!(settings.with("editor.wrap", Some(&json!("yes"))).is_err());
        assert!(settings.with("editor.nothing", None).is_err());
    }
}
