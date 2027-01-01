//! The text of `settings.toml` to the settings, value by value: one that cannot be used is told of and
//! the others hold.

use serde_json::{Value, json};
use toml_edit::{ImDocument, Item};

use crate::model::{DEFAULT_PRESET, DEFAULTS, Settings};
use crate::plain::plain;
use crate::presets::Mistake;
use crate::{Kind, Problem, SETTINGS, Setting, line_of, presets, profiles, syntax};

/// All that are written have a mistake.
const NO_PROFILE: &str = "claude.profiles: none of them can be used, so the folder of Claude Code is the usual \
                          one";

impl Settings {
    /// The settings of the text over the default ones. In place of a value that cannot be used is that
    /// of `self`, which is how it was the last time.
    pub(crate) fn read(&self, text: &str) -> (Self, Vec<Problem>) {
        let document = match ImDocument::parse(text) {
            Ok(document) => document,
            Err(error) => return (self.clone(), vec![syntax(text, &error)]),
        };
        let (mut values, last) = (DEFAULTS.values(), self.values());
        let mut problems = Vec::new();
        let (mut default_preset, mut written_profiles) = (None, None);
        for (section, item) in document.iter() {
            let span = document.key(section).and_then(toml_edit::Key::span);
            let at = span.or_else(|| item.span());
            let mut wrong = |span: Option<std::ops::Range<usize>>,
                             message: String| {
                let line = span.map(|span| line_of(text, span.start));
                problems.push(Problem { line, message });
            };
            let is_known = SETTINGS.iter().any(|it| it.path().0 == section);
            let Some(table) = item.as_table_like().filter(|_| is_known) else {
                wrong(at, format!("there is no section [{section}]"));
                continue;
            };
            for (name, item) in table.iter() {
                let span = table.key(name).and_then(toml_edit::Key::span);
                let span = span.or_else(|| item.span()).or_else(|| at.clone());
                let Some((setting, is_old)) = Setting::in_file(section, name) else {
                    wrong(span, format!("there is no setting {section}.{name}"));
                    continue;
                };
                let (_, known_as) = setting.path();
                if is_old && table.contains_key(known_as) {
                    let message = format!(
                        "{section}.{name} is there as {known_as} too, and that one holds"
                    );
                    wrong(span, message);
                    continue;
                }
                if setting.key == DEFAULT_PRESET {
                    default_preset.clone_from(&span);
                }
                if setting.kind == Kind::Profiles {
                    // Which presets there are is known only at the end.
                    written_profiles = Some((setting, item, span));
                    continue;
                }
                let value = if setting.kind == Kind::Presets {
                    presets::read(item).map(|(presets, mistakes)| {
                        for (at, message) in mistakes {
                            wrong(at.or_else(|| span.clone()), message);
                        }
                        presets
                    })
                } else {
                    Ok(plain(item).unwrap_or(Value::Null))
                };
                let checked = value.and_then(|value| {
                    setting.check(&value)?;
                    Ok(value)
                });
                match checked {
                    Ok(value) => setting.put(&mut values, value),
                    Err(message) => {
                        wrong(span, message);
                        if let Some(value) = setting.value(&last) {
                            setting.put(&mut values, value.clone());
                        }
                    }
                }
            }
        }
        if let Some((setting, item, span)) = written_profiles {
            let (profiles, mistakes) =
                read_profiles(item, &values["claude"]["presets"]);
            for (at, message) in mistakes {
                let at = at.or_else(|| span.clone());
                let line = at.map(|at| line_of(text, at.start));
                problems.push(Problem { line, message });
            }
            let profiles = profiles.or_else(|| setting.value(&last).cloned());
            if let Some(profiles) = profiles {
                setting.put(&mut values, profiles);
            }
        }
        match serde_json::from_value::<Self>(values) {
            Ok(mut settings) => {
                let is_chosen = default_preset.is_some();
                if let Err(message) = settings.claude.settle(is_chosen) {
                    let line = default_preset.map(|it| line_of(text, it.start));
                    problems.push(Problem { line, message });
                }
                (settings, problems)
            }
            Err(error) => {
                problems.push(Problem::whole(error.to_string()));
                (self.clone(), problems)
            }
        }
    }
}

/// The profiles over the presets that can be used, and what is wrong with them. They are `None` when they are no
/// list at all.
fn read_profiles(item: &Item, presets: &Value) -> (Option<Value>, Vec<Mistake>) {
    let presets = presets.as_array().into_iter().flatten();
    let presets = presets.filter_map(|it| it["name"].as_str());
    match profiles::read(item, &presets.collect::<Vec<_>>()) {
        Ok((profiles, mut mistakes)) => {
            if !mistakes.is_empty() && profiles == json!([]) {
                mistakes.push((None, NO_PROFILE.to_string()));
            }
            (Some(profiles), mistakes)
        }
        Err(message) => (None, vec![(None, message)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_of_the_user_is_over_the_default_one() {
        let text = "window.font_size = 18\n[editor]\nwrap = true\ntab_width = 8.0\n\
                    [files]\nleft_out = [\"*.log\"]\n";
        let (settings, problems) = Settings::default().read(text);
        assert_eq!(problems, []);
        assert_eq!(settings.window_font().1, 18.);
        assert_eq!((settings.editor.wrap, settings.editor.tab_width), (true, 8));
        assert_eq!(settings.files.left_out, ["*.log"]);
        assert!(settings.editor.line_numbers, "the default one");
        // What is gone from the file is as by default again.
        assert_eq!(settings.read("").0, Settings::default());
    }

    /// The names with `-` are from older versions.
    #[test]
    fn an_old_name_of_a_setting_is_read_and_the_new_one_is_over_it() {
        let text = "window.font-size = 18\n\
            [claude]\ndefault-preset = \"Mine\"\n\
            [[claude.presets]]\nname = \"Mine\"\nmode = \"acceptEdits\"\n";
        let (settings, problems) = Settings::default().read(text);
        assert_eq!(problems, []);
        assert_eq!(settings.window_font().1, 18.);
        assert_eq!(settings.claude.preset_of_new().unwrap().name, "Mine");

        for text in [
            "[editor]\ntab-width = 2\ntab_width = 3\n",
            "[editor]\ntab_width = 3\ntab-width = 2\n",
        ] {
            let (settings, problems) = Settings::default().read(text);
            assert_eq!(settings.editor.tab_width, 3);
            let line = if text.contains("3\ntab-") { 3 } else { 2 };
            assert_eq!(
                problems[0].to_string(),
                format!(
                    "line {line}: editor.tab-width is there as tab_width too, and that one holds"
                )
            );
            assert_eq!(problems.len(), 1);
        }
        // Half of each is neither.
        let (_, problems) =
            Settings::default().read("terminal.hide-mouse_while-typing = true\n");
        assert!(problems[0].message.contains("there is no setting"));
    }

    #[test]
    fn a_wrong_value_is_told_and_the_last_one_stays() {
        let (last, _) = Settings::default().read("[editor]\nfont_size = 20\n");
        let text = "[editor]\nfont_size = 200\nwrap = true\ncolour = 1\n\n[colours]\n\
                    [window]\ntheme = \"blue\"\nzoom = nan\n";
        let (settings, problems) = last.read(text);
        assert_eq!(settings.editor_font().1, 20.);
        assert!(settings.editor.wrap);
        let problems: Vec<_> = problems.iter().map(ToString::to_string).collect();
        assert_eq!(
            problems,
            [
                "line 2: editor.font_size has to be a number from 6 to 72",
                "line 4: there is no setting editor.colour",
                "line 6: there is no section [colours]",
                "line 8: window.theme has to be one of \"dark\", \"light\", \"system\"",
                "line 9: window.zoom has to be a number from 0.5 to 3",
            ]
        );
    }
}
