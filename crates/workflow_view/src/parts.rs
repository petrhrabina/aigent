//! The parts of an answer in JSON, each with the path by which `fetch` takes it.

use serde_json::Value;

/// More of them nobody reads through.
const MOST: usize = 200;

/// Longer values are cut.
const SAMPLE: usize = 80;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Part {
    /// JSONPath.
    pub(crate) path: String,
    /// What is there, or the first of more.
    pub(crate) sample: String,
    /// It can be found more times.
    pub(crate) is_many: bool,
}

/// In the order of the answer. Of a list, its first item stands for all.
pub(crate) fn parts_of(answer: &Value) -> Vec<Part> {
    let mut parts = Vec::new();
    add(answer, "$".to_string(), false, &mut parts);
    parts
}

fn add(value: &Value, path: String, is_many: bool, parts: &mut Vec<Part>) {
    if parts.len() >= MOST {
        return;
    }
    if path != "$" || !value.is_object() {
        let mut sample: String = match value {
            Value::String(text) => text.chars().take(SAMPLE + 1).collect(),
            value => value.to_string(),
        };
        if sample.chars().count() > SAMPLE {
            sample = sample.chars().take(SAMPLE).chain(['…']).collect();
        }
        parts.push(Part {
            path: path.clone(),
            sample,
            is_many,
        });
    }
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                add(value, format!("{path}{}", step_to(name)), is_many, parts);
            }
        }
        Value::Array(items) => {
            if let Some(first) = items.first() {
                add(first, format!("{path}[*]"), true, parts);
            }
        }
        _ => {}
    }
}

fn step_to(name: &str) -> String {
    let is_plain = |it: char| it.is_ascii_alphanumeric() || it == '_';
    let begins_well =
        name.starts_with(|it: char| it.is_ascii_alphabetic() || it == '_');
    match begins_well && name.chars().all(is_plain) {
        true => format!(".{name}"),
        false => {
            let name = name.replace('\\', "\\\\").replace('\'', "\\'");
            format!("['{name}']")
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_part_has_its_path() {
        let answer = json!({ "title": "A", "it's": 1,
            "author": { "first-name": "J" }, "notes": [{ "text": "x" }, { "text": "y" }],
            "empty": [] });
        let found: Vec<_> = parts_of(&answer)
            .into_iter()
            .map(|it| (it.path, it.is_many))
            .collect();
        for (path, is_many) in [
            ("$.title", false),
            (r"$['it\'s']", false),
            ("$.author", false),
            ("$.author['first-name']", false),
            ("$.notes", false),
            ("$.notes[*]", true),
            ("$.notes[*].text", true),
            ("$.empty", false),
        ] {
            assert!(
                found.contains(&(path.to_string(), is_many)),
                "{path}: {found:?}"
            );
        }
        assert_eq!(found.len(), 8);
        let long = json!({ "a": "ž".repeat(500) });
        assert_eq!(parts_of(&long)[0].sample.chars().count(), SAMPLE + 1);
        assert_eq!(parts_of(&json!([1, 2]))[1].path, "$[*]");
    }
}
