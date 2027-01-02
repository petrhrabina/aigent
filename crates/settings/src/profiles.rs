//! The profiles of `settings.toml`: a folder of Claude Code, which is an account with its conversations, and the
//! presets that are offered there. Like the presets they are only in the file of the user.

use std::env;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use toml_edit::Item;

use crate::plain::plain;
use crate::presets::{Mistake, Wrong, span, tables};

/// The keys of one profile.
pub(crate) const KEYS: [&str; 4] = [NAME, CONFIG_DIR, DEFAULT_PRESET, PRESETS];
const NAME: &str = "name";
const CONFIG_DIR: &str = "config_dir";
const DEFAULT_PRESET: &str = "default_preset";
const PRESETS: &str = "presets";

/// What a thread is made under, `[[claude.profiles]]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    /// What the user calls it. No two have the same.
    pub name: String,
    config_dir: String,
    /// Empty is none, `None` is that of `[claude]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) default_preset: Option<String>,
    /// Their names, `None` is all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) presets: Option<Vec<String>>,
}

impl Profile {
    /// The folder as it is in the file.
    #[must_use]
    pub fn written_folder(&self) -> &str {
        &self.config_dir
    }

    /// The folder of Claude Code with the settings, the login and the conversations.
    #[must_use]
    pub fn folder(&self) -> PathBuf {
        let home = env::home_dir();
        match (self.config_dir.strip_prefix('~'), home) {
            (Some(""), Some(home)) => home,
            (Some(inner), Some(home)) => home.join(inner.trim_start_matches('/')),
            _ => PathBuf::from(&self.config_dir),
        }
    }
}

/// Those that can be used, as plain values, and what is wrong with the others. `presets` are the names of those
/// that there are. An error is for what is no list of them at all.
pub(crate) fn read(
    item: &Item,
    presets: &[&str],
) -> Result<(Value, Vec<Mistake>), String> {
    let (mut profiles, mut problems) = (Vec::<Value>::new(), Vec::new());
    for table in tables(item).ok_or_else(wanted)? {
        let fields = table.iter().map(|(key, item)| (key, plain(item)));
        match profile(fields, &profiles, Some(presets)) {
            Ok(profile) => profiles.push(profile),
            Err(Wrong { key, message }) => {
                let key = key.and_then(|key| table.key(&key)?.span());
                problems.push((key.or_else(|| span(table)), message));
            }
        }
    }
    Ok((Value::Array(profiles), problems))
}

/// The same check over plain values. Which presets there are is not known here.
pub(crate) fn check(value: &Value) -> Result<(), String> {
    let mut profiles = Vec::new();
    for item in value.as_array().ok_or_else(wanted)? {
        let fields = item.as_object().ok_or_else(wanted)?.iter();
        let fields = fields.map(|(key, value)| (key.as_str(), Some(value.clone())));
        let profile = profile(fields, &profiles, None);
        profiles.push(profile.map_err(|wrong| wrong.message)?);
    }
    Ok(())
}

fn wanted() -> String {
    "claude.profiles has to be a list of [[claude.profiles]]".to_string()
}

/// One profile from its keys, a value is `None` when it is nothing that a setting has. `others` are those before
/// it.
fn profile<'a>(
    fields: impl Iterator<Item = (&'a str, Option<Value>)>,
    others: &[Value],
    known: Option<&[&str]>,
) -> Result<Value, Wrong> {
    let mut profile = json!({});
    // At the key as the user has it.
    let mut default_preset = None;
    for (written, value) in fields {
        let wrong = |message: String| Wrong {
            key: Some(written.to_string()),
            message: format!("claude.profiles: {message}"),
        };
        let key = written.replace('-', "_");
        if !KEYS.contains(&&*key) {
            let known = KEYS.join(", ");
            return Err(wrong(format!("there is no {written}, only {known}")));
        }
        if profile.get(&key).is_some() {
            return Err(wrong(format!("{key} is there twice")));
        }
        let value = value.unwrap_or(Value::Null);
        let checked = match &*key {
            NAME => name(&value, others),
            CONFIG_DIR => folder(&value),
            PRESETS => names(&value, known),
            _ => {
                default_preset = Some(written.to_string());
                preset(&value, known)
            }
        };
        profile[key] = checked.map_err(wrong)?;
    }
    for (key, what) in [(NAME, "its name"), (CONFIG_DIR, "its config_dir")] {
        if profile.get(key).is_none() {
            return Err(Wrong {
                key: None,
                message: format!("claude.profiles: a profile has to have {what}"),
            });
        }
    }
    let default = profile[DEFAULT_PRESET].as_str().unwrap_or_default();
    if !default.is_empty()
        && let Some(offered) = profile[PRESETS].as_array()
        && !offered.iter().any(|it| it == default)
    {
        return Err(Wrong {
            key: default_preset,
            message: "claude.profiles: default_preset is not among its presets"
                .into(),
        });
    }
    Ok(profile)
}

fn text(value: &Value, key: &str) -> Result<String, String> {
    let text = value.as_str().map(str::trim).map(str::to_string);
    text.ok_or_else(|| format!("{key} has to be a text in quotes"))
}

fn name(value: &Value, others: &[Value]) -> Result<Value, String> {
    let name = text(value, NAME)?;
    if name.is_empty() {
        return Err("name is empty".to_string());
    }
    if others.iter().any(|it| it[NAME] == *name) {
        return Err("another profile has the same name".to_string());
    }
    Ok(name.into())
}

fn folder(value: &Value) -> Result<Value, String> {
    let folder = text(value, CONFIG_DIR)?;
    if folder.is_empty() {
        return Err(format!("{CONFIG_DIR} is empty"));
    }
    let is_of_home = folder == "~" || folder.starts_with("~/");
    if !is_of_home && !Path::new(&folder).is_absolute() {
        return Err(format!(
            "{CONFIG_DIR} has to be a whole path, or one that begins with ~/"
        ));
    }
    Ok(folder.into())
}

/// Empty is none.
fn preset(value: &Value, known: Option<&[&str]>) -> Result<Value, String> {
    let preset = text(value, DEFAULT_PRESET)?;
    if !preset.is_empty() && known.is_some_and(|it| !it.contains(&&*preset)) {
        return Err(format!("{DEFAULT_PRESET} names no preset that can be used"));
    }
    Ok(preset.into())
}

fn names(value: &Value, known: Option<&[&str]>) -> Result<Value, String> {
    let wanted = || format!("{PRESETS} has to be a list of names of presets");
    let items = value.as_array().ok_or_else(wanted)?.iter();
    let names = items.map(|it| it.as_str().map(str::trim));
    let names: Vec<_> = names.collect::<Option<_>>().ok_or_else(wanted)?;
    if known.is_some_and(|known| names.iter().any(|it| !known.contains(it))) {
        return Err(format!(
            "{PRESETS} names one that is not there or cannot be used"
        ));
    }
    Ok(json!(names))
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
        let profiles = settings.claude.profiles.iter();
        profiles.map(|it| it.name.as_str()).collect()
    }

    const TWO: &str = "[claude]\ndefault_preset = \"Plan\"\n\n\
        [[claude.profiles]]\nname = \"Ultra\"\nconfig_dir = \"~/.claude\"\n\
        default_preset = \"Auto\"\npresets = [\"Auto\"]\n\n\
        [[claude.profiles]]\nname = \"Work\"\nconfig_dir = \"/opt/claude\"\n";

    #[test]
    fn a_profile_has_its_folder_and_its_presets() {
        let (settings, problems) = read(TWO);
        assert_eq!(problems, [] as [&str; 0]);
        assert_eq!(names(&settings), ["Ultra", "Work"]);
        let folders: Vec<_> = settings
            .claude
            .profiles
            .iter()
            .map(Profile::folder)
            .collect();
        let home = env::home_dir().unwrap();
        assert_eq!(folders, [home.join(".claude"), "/opt/claude".into()]);
        let offered = |profile: &str| -> Vec<String> {
            let presets = settings.claude.presets_of(profile);
            presets.into_iter().map(|it| it.name).collect()
        };
        let new = |profile: &str| {
            let preset = settings.claude.preset_of_new_in(profile);
            preset.map(|it| it.name.clone())
        };
        assert_eq!(offered("Ultra"), ["Auto"]);
        assert_eq!(new("Ultra").as_deref(), Some("Auto"));
        // What it does not say is as for all, and so it is without a profile.
        for profile in ["Work", "main"] {
            assert_eq!(offered(profile), ["Auto", "Plan"]);
            assert_eq!(new(profile).as_deref(), Some("Plan"));
        }
        assert_eq!(read("").0.claude.profiles, []);
    }

    #[test]
    fn a_default_preset_that_the_profile_does_not_offer_is_not_used() {
        let text = "[[claude.profiles]]\nname = \"A\"\nconfig-dir = \"~/a\"\n\
            presets = [\"Plan\"]\n\
            [[claude.profiles]]\nname = \"B\"\nconfig_dir = \"~\"\n\
            default-preset = \"\"\n";
        let (settings, problems) = read(text);
        assert_eq!(problems, [] as [&str; 0]);
        // That of all is `Auto`.
        assert_eq!(settings.claude.preset_of_new_in("A"), None);
        assert_eq!(settings.claude.preset_of_new_in("B"), None);
        assert!(settings.claude.preset_of_new().is_some());
    }

    #[test]
    fn a_wrong_profile_is_told_with_its_line_and_the_others_hold() {
        let text = "[[claude.profiles]]\nname = \"A\"\nconfig_dir = \"/a\"\n\
            [[claude.profiles]]\nname = \"A\"\nconfig_dir = \"/b\"\n\
            [[claude.profiles]]\nname = \" \"\nconfig_dir = \"/c\"\n\
            [[claude.profiles]]\nname = \"D\"\nconfig_dir = \"\"\n\
            [[claude.profiles]]\nname = \"E\"\n\
            [[claude.profiles]]\nname = \"F\"\nconfig_dir = \"f\"\n\
            [[claude.profiles]]\nname = \"G\"\nconfig_dir = \"/g\"\npresets = [\"None\"]\n\
            [[claude.profiles]]\nname = \"H\"\nconfig_dir = \"/h\"\n\
            default_preset = \"None\"\n\
            [[claude.profiles]]\nname = \"I\"\nconfig_dir = \"/i\"\n\
            default_preset = \"Auto\"\npresets = [\"Plan\"]\n\
            [[claude.profiles]]\nname = \"J\"\nconfig_dir = \"/j\"\ncolour = 1\n\
            [[claude.profiles]]\nname = \"K\"\nconfig_dir = \"/k\"\n";
        let (settings, problems) = read(text);
        assert_eq!(names(&settings), ["A", "K"]);
        assert_eq!(
            problems,
            [
                "line 5: claude.profiles: another profile has the same name",
                "line 8: claude.profiles: name is empty",
                "line 12: claude.profiles: config_dir is empty",
                "line 14: claude.profiles: a profile has to have its config_dir",
                "line 17: claude.profiles: config_dir has to be a whole path, or one that begins \
                 with ~/",
                "line 21: claude.profiles: presets names one that is not there or cannot be used",
                "line 25: claude.profiles: default_preset names no preset that can be used",
                "line 29: claude.profiles: default_preset is not among its presets",
                "line 34: claude.profiles: there is no colour, only name, config_dir, \
                 default_preset, presets",
            ]
        );
    }

    /// Threads cannot be without a profile.
    #[test]
    fn without_a_profile_that_can_be_used_the_usual_one_holds() {
        let (settings, problems) = read("[[claude.profiles]]\nname = \"A\"\n");
        assert_eq!(names(&settings), [] as [&str; 0]);
        assert_eq!(
            problems,
            [
                "line 2: claude.profiles: a profile has to have its config_dir",
                "line 1: claude.profiles: none of them can be used, so the folder of Claude Code \
                 is the usual one",
            ]
        );
        let (_, problems) = read("[claude]\nprofiles = 3\n");
        assert_eq!(
            problems,
            ["line 2: claude.profiles has to be a list of [[claude.profiles]]"]
        );
        // The presets are known wherever they are written.
        let text = "[[claude.profiles]]\nname = \"A\"\nconfig_dir = \"/a\"\n\
            default_preset = \"Mine\"\n[[claude.presets]]\nname = \"Mine\"\n";
        let (settings, problems) = read(text);
        assert_eq!(problems, [] as [&str; 0]);
        let preset = settings.claude.preset_of_new_in("A").unwrap();
        assert_eq!(preset.name, "Mine");
    }
}
