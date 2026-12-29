//! The text of `settings.toml` to the settings, value by value: one that cannot be used is told of and
//! the others hold.

use serde_json::{Map, Number, Value};
use toml_edit::{ImDocument, Item, TableLike};

use crate::model::{DEFAULTS, Settings};
use crate::{Problem, SETTINGS, Setting, line_of, syntax};

/// All that is in the text, as plain values.
pub(crate) fn values(text: &str) -> Result<Value, Problem> {
    let document = ImDocument::parse(text).map_err(|it| syntax(text, &it))?;
    Ok(object(document.as_table()))
}

fn object(table: &dyn TableLike) -> Value {
    let items = table.iter();
    let items =
        items.filter_map(|(key, item)| Some((key.to_string(), plain(item)?)));
    Value::Object(items.collect::<Map<_, _>>())
}

/// The value without its place in the text. `None` for what no setting has, such as a date.
fn plain(item: &Item) -> Option<Value> {
    if let Some(table) = item.as_table_like() {
        return Some(object(table));
    }
    plain_value(item.as_value()?)
}

fn plain_value(value: &toml_edit::Value) -> Option<Value> {
    use toml_edit::Value as Toml;
    Some(match value {
        Toml::String(text) => Value::from(text.value().as_str()),
        Toml::Integer(number) => Value::from(*number.value()),
        Toml::Float(number) => Value::Number(Number::from_f64(*number.value())?),
        Toml::Boolean(is_so) => Value::from(*is_so.value()),
        Toml::Array(items) => {
            let items = items.iter().map(plain_value);
            Value::Array(items.collect::<Option<Vec<_>>>()?)
        }
        Toml::InlineTable(table) => object(table),
        Toml::Datetime(_) => return None,
    })
}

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
        for (section, item) in document.iter() {
            let span = document.key(section).and_then(|key| key.span());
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
                let span = table.key(name).and_then(|key| key.span());
                let span = span.or_else(|| item.span()).or_else(|| at.clone());
                let Some(setting) = Setting::find(&key) else {
                    wrong(span, format!("there is no setting {key}"));
                    continue;
                };
                let value = plain(item).unwrap_or(Value::Null);
                match setting.check(&value) {
                    Ok(()) => setting.put(&mut values, value),
                    Err(message) => {
                        wrong(span, message);
                        if let Some(value) = setting.value(&last) {
                            setting.put(&mut values, value.clone());
                        }
                    }
                }
            }
        }
        match serde_json::from_value(values) {
            Ok(settings) => (settings, problems),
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
