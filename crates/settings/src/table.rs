//! The table of the settings: what they are called, what they do and what they can be. The window of
//! settings is drawn from it and the values of a file are checked by it.

use serde_json::Value;

use crate::model::{DEFAULTS, PALETTE};
use crate::{Color, presets, profiles};

/// The number without its fraction, if that is nothing.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a number under 2^53 without a fraction is the same in both types"
)]
pub(crate) fn whole(number: f64) -> Option<i64> {
    const EXACT: f64 = 9_007_199_254_740_992.;
    (number.fract() == 0. && number.abs() < EXACT).then_some(number as i64)
}

/// One setting.
#[derive(Debug, PartialEq)]
pub struct Setting {
    /// The section and the name in it, `editor.font_size`.
    pub key: &'static str,
    /// What it is called in the window.
    pub title: &'static str,
    /// What it does, in one sentence.
    pub about: &'static str,
    /// What it can be.
    pub kind: Kind,
}

/// What the value can be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// On or off.
    Switch,
    /// A number, with a fraction too.
    Number {
        /// The least one.
        min: f64,
        /// The greatest one.
        max: f64,
        /// How much one press adds.
        step: f64,
    },
    /// A number without a fraction.
    Whole {
        /// The least one.
        min: f64,
        /// The greatest one.
        max: f64,
        /// How much one press adds.
        step: f64,
    },
    /// One line of text.
    Text,
    /// The family of a font.
    Font,
    /// The name of a theme, a dark or a light one.
    Theme {
        /// Whether it is a dark one.
        is_dark: bool,
    },
    /// One of these, each with its label.
    Choice(&'static [(&'static str, &'static str)]),
    /// Texts.
    List,
    /// A colour, `#292C33`.
    Color,
    /// The presets of Claude. They are written by hand, the window only shows them.
    Presets,
    /// The name of one of the presets, empty is none.
    Preset,
    /// The profiles of Claude. They are written by hand too.
    Profiles,
    /// So many colours.
    Colors {
        /// Not one more nor less.
        count: usize,
    },
}

const fn setting(
    key: &'static str,
    title: &'static str,
    about: &'static str,
    kind: Kind,
) -> Setting {
    Setting {
        key,
        title,
        about,
        kind,
    }
}

const FONT_SIZE: Kind = Kind::Number {
    min: 6.,
    max: 72.,
    step: 1.,
};

/// All of them in the order of the window.
pub const SETTINGS: [Setting; 44] = [
    setting(
        "window.theme",
        "Theme",
        "The dark one, the light one, or by the system.",
        Kind::Choice(&[
            ("dark", "Dark"),
            ("light", "Light"),
            ("system", "As the system"),
        ]),
    ),
    setting(
        "window.dark_theme",
        "Dark theme",
        "Your own ones are in ~/.aigent/themes.",
        Kind::Theme { is_dark: true },
    ),
    setting(
        "window.light_theme",
        "Light theme",
        "Your own ones are in ~/.aigent/themes.",
        Kind::Theme { is_dark: false },
    ),
    setting(
        "window.font_family",
        "Font",
        "Of all but code. Empty is that of the system.",
        Kind::Font,
    ),
    setting(
        "window.font_size",
        "Font size",
        "The other sizes in the window go with it.",
        Kind::Number {
            min: 8.,
            max: 32.,
            step: 1.,
        },
    ),
    setting(
        "window.zoom",
        "Zoom",
        "How many times larger all the letters are, those of code too.",
        Kind::Number {
            min: 0.5,
            max: 3.,
            step: 0.1,
        },
    ),
    setting(
        "editor.font_family",
        "Font",
        "Of code in the whole window.",
        Kind::Font,
    ),
    setting(
        "editor.font_size",
        "Font size",
        "Of code in the whole window.",
        FONT_SIZE,
    ),
    setting(
        "editor.line_height",
        "Line height",
        "Times the size of the font.",
        Kind::Number {
            min: 1.,
            max: 3.,
            step: 0.1,
        },
    ),
    setting(
        "editor.tab_width",
        "Tab width",
        "Of the character of a tab. What the key Tab writes is seen from the file.",
        Kind::Whole {
            min: 1.,
            max: 16.,
            step: 1.,
        },
    ),
    setting(
        "editor.wrap",
        "Wrap long lines",
        "They go on below in place of beyond the edge.",
        Kind::Switch,
    ),
    setting(
        "editor.show_whitespace",
        "Show whitespace",
        "Marks in the place of spaces and tabs.",
        Kind::Switch,
    ),
    setting(
        "editor.indent_guides",
        "Indent guides",
        "Lines that join what is indented the same.",
        Kind::Switch,
    ),
    setting(
        "editor.line_numbers",
        "Line numbers",
        "Next to the text.",
        Kind::Switch,
    ),
    setting(
        "editor.scroll_beyond_last_line",
        "Scroll beyond the last line",
        "The end of a file can be in the middle of the window.",
        Kind::Switch,
    ),
    setting(
        "editor.close_brackets",
        "Close brackets",
        "A bracket or a quote is written with its other half.",
        Kind::Switch,
    ),
    setting(
        "editor.format_on_save",
        "Format on save",
        "By the language server, when it can do it.",
        Kind::Switch,
    ),
    setting(
        "editor.autosave_delay",
        "Autosave after",
        "Milliseconds after the last letter, 0 is never. It does not format, and it never writes over \
         what another program has written.",
        Kind::Whole {
            min: 0.,
            max: 600_000.,
            step: 500.,
        },
    ),
    setting(
        "terminal.font_family",
        "Font",
        "Empty is that of the editor.",
        Kind::Font,
    ),
    setting(
        "terminal.font_size",
        "Font size",
        "0 is that of the editor.",
        Kind::Number {
            min: 0.,
            max: 72.,
            step: 1.,
        },
    ),
    setting(
        "terminal.line_height",
        "Line height",
        "Times the height of the font. With more than 1 the lines of frames do not join.",
        Kind::Number {
            min: 1.,
            max: 2.,
            step: 0.1,
        },
    ),
    setting(
        "terminal.padding",
        "Padding",
        "The empty place around the text, in pixels.",
        Kind::Number {
            min: 0.,
            max: 64.,
            step: 1.,
        },
    ),
    setting(
        "terminal.cursor_blink",
        "Blinking cursor",
        "A program can say otherwise.",
        Kind::Switch,
    ),
    setting(
        "terminal.hide_mouse_while_typing",
        "Hide the mouse while typing",
        "It is back once it moves.",
        Kind::Switch,
    ),
    setting(
        "terminal.click_moves_cursor",
        "Click moves the cursor",
        "A click into the command that you write takes the cursor there. It needs a shell that is integrated with the terminal.",
        Kind::Switch,
    ),
    setting(
        "terminal.scrollback",
        "History",
        "How many lines can be scrolled back to.",
        Kind::Whole {
            min: 0.,
            max: 1_000_000.,
            step: 1000.,
        },
    ),
    setting(
        "terminal.notify_after_seconds",
        "Notify after",
        "A command or a task that ran at least so many seconds sends a notification of macOS when you \
         are elsewhere, 0 never. A command needs a shell that is integrated with the terminal.",
        Kind::Whole {
            min: 0.,
            max: 86_400.,
            step: 5.,
        },
    ),
    setting(
        "terminal.foreground",
        "Text",
        "The colour of a text, as #FFFFFF.",
        Kind::Color,
    ),
    setting(
        "terminal.background",
        "Background",
        "What is behind the text.",
        Kind::Color,
    ),
    setting(
        "terminal.bold_color",
        "Bold text",
        "Of one that has no colour of its own.",
        Kind::Color,
    ),
    setting(
        "terminal.cursor_color",
        "Cursor",
        "The colour of the cursor.",
        Kind::Color,
    ),
    setting(
        "terminal.cursor_text",
        "Text under the cursor",
        "The colour of the character under the cursor.",
        Kind::Color,
    ),
    setting(
        "terminal.selection_foreground",
        "Selected text",
        "The colour of a selected text.",
        Kind::Color,
    ),
    setting(
        "terminal.selection_background",
        "Behind a selected text",
        "What is behind a selected text.",
        Kind::Color,
    ),
    setting(
        "terminal.split_color",
        "Line between splits",
        "The colour of the line between two terminals.",
        Kind::Color,
    ),
    setting(
        "terminal.palette",
        "Palette",
        "The eight colours that programs choose from and their bright forms, between spaces: black, red, green, yellow, blue, magenta, cyan and white.",
        Kind::Colors { count: PALETTE },
    ),
    setting(
        "terminal.shell",
        "Shell",
        "The program of new terminals. Empty is your login shell.",
        Kind::Text,
    ),
    setting(
        "terminal.shell_arguments",
        "Arguments of the shell",
        "Between spaces. They are for the shell above, your login shell has its own.",
        Kind::List,
    ),
    setting(
        "files.left_out",
        "Left out",
        "What the tree, the list of files and the search do not have, as in .gitignore, between spaces.",
        Kind::List,
    ),
    setting(
        "claude.program",
        "Claude Code",
        "The full path of the program. Empty is the one that is found. It holds from the next start of \
         Aigent when Claude runs already.",
        Kind::Text,
    ),
    setting(
        "claude.default_preset",
        "Preset of new threads",
        "What a new thread starts with. Empty is the last model and effort, and the mode that asks.",
        Kind::Preset,
    ),
    setting(
        "claude.profiles",
        "Profiles",
        "Folders of Claude Code, each with its account and its conversations, and the presets that are \
         offered there. A new thread is made under one of them, workflows run under the first one. \
         Without them there is only the usual folder, ~/.claude or that of CLAUDE_CONFIG_DIR.",
        Kind::Profiles,
    ),
    setting(
        "claude.presets",
        "Presets",
        "Named choices of model, effort and mode, and a text for the system prompt. Each is a button \
         below the message. Those that you write in settings.toml take the place of the default ones.",
        Kind::Presets,
    ),
    setting(
        "plugins.folder",
        "Folder of plugins",
        "The full path of a repository of plugins, with index.toml. The language server of a file that \
         you open is installed from it when it is missing. Empty installs nothing.",
        Kind::Text,
    ),
];

impl Setting {
    #[must_use]
    /// The one with this key.
    pub fn find(key: &str) -> Option<&'static Self> {
        SETTINGS.iter().find(|it| it.key == key)
    }

    /// The one that is called so in a file, and whether that is its older form, with `-` in place of `_`.
    pub(crate) fn in_file(
        section: &str,
        name: &str,
    ) -> Option<(&'static Self, bool)> {
        SETTINGS.iter().find_map(|it| {
            let (of, own) = it.path();
            let is_old = own != name;
            let is_it = of == section && (!is_old || own.replace('_', "-") == name);
            is_it.then_some((it, is_old))
        })
    }

    /// The section and the name in it.
    pub(crate) fn path(&self) -> (&'static str, &'static str) {
        self.key.split_once('.').expect("a key has its section")
    }

    /// Its value among [`Settings::values`](crate::Settings::values).
    #[must_use]
    pub fn value<'a>(&self, values: &'a Value) -> Option<&'a Value> {
        let (section, name) = self.path();
        values.get(section)?.get(name)
    }

    pub(crate) fn put(&self, values: &mut Value, value: Value) {
        let (section, name) = self.path();
        values[section][name] = self.plain(value);
    }

    /// A whole number is one without a fraction also when it came as `4.0`, and a colour has large letters.
    pub(crate) fn plain(&self, value: Value) -> Value {
        match (&self.kind, value) {
            (Kind::Whole { .. }, Value::Number(number)) => {
                let plain = number.as_f64().and_then(whole);
                plain.map_or(Value::Number(number), Value::from)
            }
            (Kind::Color, Value::String(color)) => color.to_uppercase().into(),
            (Kind::Colors { .. }, Value::Array(colors)) => {
                let colors = colors.iter().filter_map(Value::as_str);
                colors.map(str::to_uppercase).collect()
            }
            (_, value) => value,
        }
    }

    /// The value of `defaults/settings.toml`.
    ///
    /// # Panics
    ///
    /// Never, a test looks that each setting has one.
    #[must_use]
    pub fn default_value(&self) -> Value {
        let value = self.value(&DEFAULTS.values()).cloned();
        value.expect("each setting has its default")
    }

    /// Whether the value is the default one. `13` and `13.0` are the same, and so are `#ff0000` and `#FF0000`.
    #[must_use]
    #[expect(
        clippy::float_cmp,
        reason = "both are as they were written, nothing was counted with them"
    )]
    pub fn is_default(&self, value: &Value) -> bool {
        let default = self.default_value();
        match (value.as_f64(), default.as_f64()) {
            (Some(value), Some(default)) => value == default,
            _ => self.plain(value.clone()) == default,
        }
    }

    /// An error says what the value has to be.
    pub(crate) fn check(&self, value: &Value) -> Result<(), String> {
        let (is_right, wanted) = match self.kind {
            Kind::Switch => (value.is_boolean(), "true or false".to_string()),
            Kind::Number { min, max, .. } => {
                let number = value.as_f64();
                (
                    number.is_some_and(|it| (min..=max).contains(&it)),
                    format!("a number from {min} to {max}"),
                )
            }
            Kind::Whole { min, max, .. } => {
                let number = value.as_f64().filter(|it| it.fract() == 0.);
                (
                    number.is_some_and(|it| (min..=max).contains(&it)),
                    format!("a whole number from {min} to {max}"),
                )
            }
            Kind::Presets => return presets::check(value),
            Kind::Profiles => return profiles::check(value),
            Kind::Text | Kind::Font | Kind::Theme { .. } | Kind::Preset => {
                (value.is_string(), "a text in quotes".to_string())
            }
            Kind::Choice(choices) => {
                let names = choices.iter().map(|(name, _)| format!("\"{name}\""));
                let names: Vec<_> = names.collect();
                let is_one = choices.iter().any(|(name, _)| value == name);
                (is_one, format!("one of {}", names.join(", ")))
            }
            Kind::List => {
                let items = value.as_array();
                (
                    items.is_some_and(|it| it.iter().all(Value::is_string)),
                    "a list of texts".to_string(),
                )
            }
            Kind::Color => (is_color(value), "a colour as \"#292C33\"".to_string()),
            Kind::Colors { count } => {
                let colors = value.as_array();
                (
                    colors.is_some_and(|it| {
                        it.len() == count && it.iter().all(is_color)
                    }),
                    format!("a list of {count} colours as \"#292C33\""),
                )
            }
        };
        if is_right {
            Ok(())
        } else {
            Err(format!("{} has to be {wanted}", self.key))
        }
    }
}

fn is_color(value: &Value) -> bool {
    value.as_str().is_some_and(|it| it.parse::<Color>().is_ok())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::json;

    use super::*;

    fn keys_of(values: &Value) -> BTreeSet<String> {
        let sections = values.as_object().unwrap().iter();
        let keys = sections.flat_map(|(section, settings)| {
            let names = settings.as_object().unwrap().keys();
            names.map(move |name| format!("{section}.{name}"))
        });
        keys.collect()
    }

    #[test]
    fn the_table_has_all_settings_and_their_defaults_fit() {
        let table: BTreeSet<_> =
            SETTINGS.iter().map(|it| it.key.to_string()).collect();
        assert_eq!(table.len(), SETTINGS.len(), "one is there twice");
        assert_eq!(table, keys_of(&DEFAULTS.values()));
        for setting in &SETTINGS {
            assert_eq!(setting.check(&setting.default_value()), Ok(()));
            assert!(setting.is_default(&setting.default_value()));
        }
        // Nothing in the default file is unknown.
        let file = include_str!("../../../defaults/settings.toml");
        assert_eq!(keys_of(&crate::plain::values(file).unwrap()), table);
    }

    /// How the schema says that a text is a colour.
    const COLOR: &str = "^#[0-9A-Fa-f]{6}$";

    /// An editor that checks the settings by the schema calls what is not in it a mistake.
    #[test]
    fn the_schema_has_the_same_settings() {
        let schema = include_str!("../../../assets/schemas/settings.json");
        let schema: Value = serde_json::from_str(schema).unwrap();
        let sections = schema["properties"].as_object().unwrap();
        for setting in &SETTINGS {
            let (section, name) = setting.path();
            let described = &sections[section]["properties"][name];
            assert_eq!(described["description"], setting.about, "{}", setting.key);
            let kind = match setting.kind {
                Kind::Switch => "boolean",
                Kind::Number { .. } => "number",
                Kind::Whole { .. } => "integer",
                Kind::List
                | Kind::Colors { .. }
                | Kind::Presets
                | Kind::Profiles => "array",
                _ => "string",
            };
            assert_eq!(described["type"], kind, "{}", setting.key);
            match setting.kind {
                Kind::Number { min, max, .. } | Kind::Whole { min, max, .. } => {
                    let limits =
                        ["minimum", "maximum"].map(|it| described[it].as_f64());
                    assert_eq!(limits, [Some(min), Some(max)], "{}", setting.key);
                }
                Kind::Choice(choices) => {
                    let names = choices.iter().map(|(name, _)| *name);
                    let names = json!(names.collect::<Vec<_>>());
                    assert_eq!(described["enum"], names, "{}", setting.key);
                }
                Kind::Color => {
                    assert_eq!(described["pattern"], COLOR, "{}", setting.key);
                }
                Kind::Colors { count } => {
                    assert_eq!(described["items"]["pattern"], COLOR);
                    assert_eq!(described["minItems"], count);
                    assert_eq!(described["maxItems"], count);
                }
                Kind::Presets => {
                    let preset = &described["items"];
                    assert_eq!(preset["required"], json!(["name"]));
                    assert_eq!(preset["additionalProperties"], false);
                    let keys = preset["properties"].as_object().unwrap().keys();
                    let keys: BTreeSet<_> = keys.map(String::as_str).collect();
                    assert_eq!(keys, presets::KEYS.into_iter().collect());
                    let modes = &preset["properties"]["mode"]["enum"];
                    assert_eq!(*modes, json!(crate::PRESET_MODES));
                }
                Kind::Profiles => {
                    let profile = &described["items"];
                    assert_eq!(profile["required"], json!(["name", "config_dir"]));
                    assert_eq!(profile["additionalProperties"], false);
                    let keys = profile["properties"].as_object().unwrap().keys();
                    let keys: BTreeSet<_> = keys.map(String::as_str).collect();
                    assert_eq!(keys, profiles::KEYS.into_iter().collect());
                }
                _ => {}
            }
        }
        let count = sections
            .values()
            .map(|it| it["properties"].as_object().unwrap().len());
        assert_eq!(count.sum::<usize>(), SETTINGS.len());
    }
}
