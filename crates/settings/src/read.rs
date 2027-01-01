//! The text of `settings.toml` to the settings, value by value: one that cannot be used is told of and
//! the others hold.

use serde_json::Value;
use toml_edit::ImDocument;

use crate::model::{DEFAULT_PRESET, DEFAULTS, Settings};
use crate::plain::plain;
use crate::{Kind, Problem, SETTINGS, Setting, line_of, presets, syntax};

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
        let mut default_preset = None;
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
                let key = format!("{section}.{name}");
                let span = table.key(name).and_then(toml_edit::Key::span);
                let span = span.or_else(|| item.span()).or_else(|| at.clone());
                let Some(setting) = Setting::find(&key) else {
                    wrong(span, format!("there is no setting {key}"));
                    continue;
                };
                if key == DEFAULT_PRESET {
                    default_preset.clone_from(&span);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_of_the_user_is_over_the_default_one() {
        let text = "window.font-size = 18\n[editor]\nwrap = true\ntab-width = 8.0\n\
                    [files]\nleft-out = [\"*.log\"]\n";
        let (settings, problems) = Settings::default().read(text);
        assert_eq!(problems, []);
        assert_eq!(settings.window_font().1, 18.);
        assert_eq!((settings.editor.wrap, settings.editor.tab_width), (true, 8));
        assert_eq!(settings.files.left_out, ["*.log"]);
        assert!(settings.editor.line_numbers, "the default one");
        // What is gone from the file is as by default again.
        assert_eq!(settings.read("").0, Settings::default());
    }

    #[test]
    fn a_wrong_value_is_told_and_the_last_one_stays() {
        let (last, _) = Settings::default().read("[editor]\nfont-size = 20\n");
        let text = "[editor]\nfont-size = 200\nwrap = true\ncolour = 1\n\n[colours]\n\
                    [window]\ntheme = \"blue\"\nzoom = nan\n";
        let (settings, problems) = last.read(text);
        assert_eq!(settings.editor_font().1, 20.);
        assert!(settings.editor.wrap);
        let problems: Vec<_> = problems.iter().map(ToString::to_string).collect();
        assert_eq!(
            problems,
            [
                "line 2: editor.font-size has to be a number from 6 to 72",
                "line 4: there is no setting editor.colour",
                "line 6: there is no section [colours]",
                "line 8: window.theme has to be one of \"dark\", \"light\", \"system\"",
                "line 9: window.zoom has to be a number from 0.5 to 3",
            ]
        );
    }
}
