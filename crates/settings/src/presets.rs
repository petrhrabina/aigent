//! The presets of `settings.toml`: what one can have Claude work with by one click.
//!
//! They are only in the default settings and in the file of the user. A project has no settings of its
//! own, so a repository that somebody else wrote cannot add one.

use std::fmt;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use toml_edit::{Item, TableLike};

/// The keys of one preset.
pub(crate) const KEYS: [&str; 5] = ["name", "model", "effort", MODE, "system"];
const MODE: &str = "mode";

/// The modes that a preset can have, as Claude Code calls them.
pub const PRESET_MODES: [&str; 5] =
    ["default", "acceptEdits", "plan", "auto", "dontAsk"];

/// The mode in which Claude never asks. Only the settings of Claude Code can choose it.
const BYPASS: &str = "bypassPermissions";

/// A named choice of how Claude works, `[[claude.presets]]`. What it does not name stays as it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    /// What the user calls it. No two have the same.
    pub name: String,
    /// What Claude Code knows the model by, such as `opus`, or the whole name of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// How much Claude thinks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// One of [`PRESET_MODES`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// What is added to the system prompt of a thread that starts with the preset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<SystemText>,
}

/// A text for the system prompt. It is private, so what is made for a log has only its length.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SystemText(String);

impl SystemText {
    /// This text.
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The text itself, for Claude and for the database.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SystemText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} bytes", self.0.len())
    }
}

/// What is wrong, and at which key when it is about one.
pub(crate) struct Wrong {
    pub(crate) key: Option<String>,
    pub(crate) message: String,
}

/// A preset or a profile that is left out: the place of what is wrong, and what the user has to know.
pub(crate) type Mistake = (Option<Range<usize>>, String);

/// Those that can be used, as plain values, and what is wrong with the others. An error is for what is no
/// list of them at all.
pub(crate) fn read(item: &Item) -> Result<(Value, Vec<Mistake>), String> {
    let (mut presets, mut problems) = (Vec::<Value>::new(), Vec::new());
    for table in tables(item).ok_or_else(wanted)? {
        let fields = table.iter().map(|(key, item)| (key, item.as_str()));
        match preset(fields, &presets) {
            Ok(preset) => presets.push(preset),
            Err(Wrong { key, message }) => {
                let key = key.and_then(|key| table.key(&key)?.span());
                problems.push((key.or_else(|| span(table)), message));
            }
        }
    }
    Ok((Value::Array(presets), problems))
}

/// `[[claude.presets]]` and the like, or the same as a list on one line.
pub(crate) fn tables(item: &Item) -> Option<Vec<&dyn TableLike>> {
    if let Some(tables) = item.as_array_of_tables() {
        return Some(tables.iter().map(|it| it as &dyn TableLike).collect());
    }
    let items = item.as_array()?.iter();
    let tables = items.map(|it| Some(it.as_inline_table()? as &dyn TableLike));
    tables.collect()
}

/// The place of the first key, a table of either form does not say its own.
pub(crate) fn span(table: &dyn TableLike) -> Option<Range<usize>> {
    let (key, _) = table.iter().next()?;
    table.key(key)?.span()
}

/// The same check over plain values.
pub(crate) fn check(value: &Value) -> Result<(), String> {
    let mut presets = Vec::new();
    for item in value.as_array().ok_or_else(wanted)? {
        let fields = item.as_object().ok_or_else(wanted)?.iter();
        let fields = fields.map(|(key, value)| (key.as_str(), value.as_str()));
        presets.push(preset(fields, &presets).map_err(|wrong| wrong.message)?);
    }
    Ok(())
}

fn wanted() -> String {
    "claude.presets has to be a list of [[claude.presets]]".to_string()
}

/// One preset from its keys, a value is `None` when it is no text. `others` are those before it.
fn preset<'a>(
    fields: impl Iterator<Item = (&'a str, Option<&'a str>)>,
    others: &[Value],
) -> Result<Value, Wrong> {
    let mut preset = json!({});
    for (key, text) in fields {
        let wrong = |message: String| Wrong {
            key: Some(key.to_string()),
            message: format!("claude.presets: {message}"),
        };
        if !KEYS.contains(&key) {
            let known = KEYS.join(", ");
            return Err(wrong(format!("there is no {key}, only {known}")));
        }
        let text = text.map(str::trim).filter(|it| !it.is_empty());
        let text =
            text.ok_or_else(|| wrong(format!("{key} has to be a text in quotes")))?;
        if key == MODE && text == BYPASS {
            return Err(wrong(format!(
                "{BYPASS} is no mode of a preset, Claude would never ask. Only the settings of \
                 Claude Code can choose it"
            )));
        }
        if key == MODE && !PRESET_MODES.contains(&text) {
            let modes = PRESET_MODES.join(", ");
            return Err(wrong(format!("the mode has to be one of {modes}")));
        }
        if key == "name" && others.iter().any(|it| it["name"] == text) {
            return Err(wrong("another preset has the same name".to_string()));
        }
        preset[key] = text.into();
    }
    if preset.get("name").is_none() {
        return Err(Wrong {
            key: None,
            message: "claude.presets: a preset has to have its name".to_string(),
        });
    }
    Ok(preset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Problem, Settings};

    fn read(text: &str) -> (Settings, Vec<String>) {
        let (settings, problems) = Settings::default().read(text);
        let problems: Vec<_> = problems.iter().map(Problem::to_string).collect();
        (settings, problems)
    }

    fn names(settings: &Settings) -> Vec<&str> {
        let presets = settings.claude.presets.iter();
        presets.map(|it| it.name.as_str()).collect()
    }

    const TWO: &str = "[claude]\ndefault_preset = \"Daily\"\n\n\
        [[claude.presets]]\nname = \"Daily\"\nmodel = \"opus\"\neffort = \"medium\"\n\
        mode = \"plan\"\nsystem = \"Be brief.\"\n\n\
        [[claude.presets]]\nname = \"Plan\"\nmode = \"plan\"\n";

    /// The default ones are there without a file. Those of the user take the place of all of them, and
    /// need not have the one that new threads start with by default.
    #[test]
    fn the_default_presets_hold_until_the_user_writes_others() {
        let (settings, problems) = read("");
        assert_eq!(problems, [] as [&str; 0]);
        assert_eq!(names(&settings), ["Auto", "Plan"]);
        assert_eq!(settings.claude.preset_of_new().unwrap().name, "Auto");

        let none = [] as [&str; 0];
        for (text, there) in [
            ("[[claude.presets]]\nname = \"Mine\"\n", &["Mine"][..]),
            ("claude.presets = []\n", &none[..]),
            ("claude.default_preset = \"\"\n", &["Auto", "Plan"][..]),
        ] {
            let (settings, problems) = read(text);
            assert_eq!(problems, [] as [&str; 0], "{text}");
            assert_eq!(names(&settings), there, "{text}");
            assert_eq!(settings.claude.preset_of_new(), None, "{text}");
        }

        // The window puts it back to the default one, which is not among these.
        let (mine, _) = read("[[claude.presets]]\nname = \"Mine\"\n");
        let back = mine.with("claude.default_preset", None).unwrap();
        assert_eq!(back.claude.default_preset, "");
        // To write it there is another thing, that is a mistake.
        let (_, problems) = read(
            "[claude]\ndefault_preset = \"Auto\"\n[[claude.presets]]\nname = \"Mine\"\n",
        );
        assert_eq!(
            problems,
            ["line 2: claude.default_preset names no preset that can be used"]
        );
    }

    #[test]
    fn the_presets_come_in_their_order_with_what_they_name() {
        let (settings, problems) = read(TWO);
        assert_eq!(problems, [] as [&str; 0]);
        let daily = Preset {
            name: "Daily".into(),
            model: Some("opus".into()),
            effort: Some("medium".into()),
            mode: Some("plan".into()),
            system: Some(SystemText::new("Be brief.")),
        };
        let plan = Preset {
            name: "Plan".into(),
            model: None,
            effort: None,
            mode: Some("plan".into()),
            system: None,
        };
        assert_eq!(settings.claude.presets, [daily.clone(), plan]);
        assert_eq!(settings.claude.preset_of_new(), Some(&daily));
        // The same on one line, and without a default one.
        let (settings, problems) =
            read("claude.presets = [{ name = \"A\" }, { name = \"B\" }]\n");
        assert_eq!(problems, [] as [&str; 0]);
        assert_eq!(names(&settings), ["A", "B"]);
        assert_eq!(settings.claude.preset_of_new(), None);
    }

    #[test]
    fn a_wrong_preset_is_told_with_its_line_and_the_others_hold() {
        let text = "[[claude.presets]]\nname = \"A\"\n\
            [[claude.presets]]\nmodel = \"opus\"\n\
            [[claude.presets]]\nname = \"B\"\nmode = \"bypassPermissions\"\n\
            [[claude.presets]]\nname = \"C\"\nmode = \"fast\"\n\
            [[claude.presets]]\nname = \"D\"\ncolour = \"red\"\n\
            [[claude.presets]]\nname = \"E\"\neffort = 3\n\
            [[claude.presets]]\nname = \"A\"\n\
            [[claude.presets]]\nname = \"F\"\nsystem = 1979-05-27\n\
            [[claude.presets]]\nname = \"G\"\n";
        let (settings, problems) = read(text);
        assert_eq!(names(&settings), ["A", "G"]);
        assert_eq!(
            problems,
            [
                "line 4: claude.presets: a preset has to have its name",
                "line 7: claude.presets: bypassPermissions is no mode of a preset, Claude would \
                 never ask. Only the settings of Claude Code can choose it",
                "line 10: claude.presets: the mode has to be one of default, acceptEdits, plan, \
                 auto, dontAsk",
                "line 13: claude.presets: there is no colour, only name, model, effort, mode, system",
                "line 16: claude.presets: effort has to be a text in quotes",
                "line 18: claude.presets: another preset has the same name",
                "line 21: claude.presets: system has to be a text in quotes",
            ]
        );
        let (_, problems) = read("[claude]\npresets = 3\n");
        assert_eq!(
            problems,
            ["line 2: claude.presets has to be a list of [[claude.presets]]"]
        );
    }

    #[test]
    fn a_default_preset_that_is_not_there_is_told() {
        let text = TWO.replace("name = \"Daily\"", "name = \"Other\"");
        let (settings, problems) = read(&text);
        assert_eq!(settings.claude.preset_of_new(), None);
        assert_eq!(settings.claude.default_preset, "");
        assert_eq!(
            problems,
            ["line 2: claude.default_preset names no preset that can be used"]
        );
        let (settings, _) = read(TWO);
        let wrong = settings.with("claude.default_preset", Some(&json!("None")));
        assert!(wrong.is_err());
        let plan = settings.with("claude.default_preset", Some(&json!("Plan")));
        assert_eq!(plan.unwrap().claude.preset_of_new().unwrap().name, "Plan");
    }

    /// Settings can come to a log as a whole.
    #[test]
    fn the_text_for_claude_is_in_no_log() {
        let (settings, _) = read(TWO);
        let told = format!("{settings:?}");
        assert!(
            told.contains("9 bytes") && !told.contains("brief"),
            "{told}"
        );
        let (_, problems) = read(&TWO.replace("\"Be brief.\"", "[\"Be brief.\"]"));
        assert!(!problems[0].contains("brief"), "{problems:?}");
    }
}
