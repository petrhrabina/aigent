//! Pages in the input of a run: a text whose schema has `"format": "page"` is the name of a page. Here it is only
//! found where they are, [`crate::pages`] reads them.

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use crate::shape::{DEEPEST, NOTES, PAGE};

/// Whether the schema is that of a page, without its references.
fn is_page(schema: &Value) -> bool {
    let types = &schema["type"];
    let has_text = |it: &Value| it == "string";
    let is_text = has_text(types)
        || types.as_array().is_some_and(|it| it.iter().any(has_text));
    schema["format"] == PAGE && is_text
}

fn target<'a>(root: &'a Value, schema: &'a Value) -> Option<(&'a str, &'a Value)> {
    let reference = schema["$ref"].as_str()?;
    let target = root.pointer(reference.strip_prefix('#')?)?;
    Some((reference, target))
}

fn resolved<'a>(root: &'a Value, mut schema: &'a Value) -> &'a Value {
    for _ in 0..DEEPEST {
        match target(root, schema) {
            Some((_, inner)) => schema = inner,
            None => break,
        }
    }
    schema
}

/// Whether there is a page anywhere in the schema.
#[must_use]
pub fn has_page(root: &Value) -> bool {
    mentions(root, root, &mut BTreeSet::new())
}

fn mentions(root: &Value, schema: &Value, seen: &mut BTreeSet<String>) -> bool {
    if let Some((reference, target)) = target(root, schema)
        && seen.insert(reference.to_string())
        && mentions(root, target, seen)
    {
        return true;
    }
    match schema {
        Value::Object(fields) => {
            schema["format"] == PAGE
                || fields
                    .iter()
                    .filter(|(name, _)| !is_note(name))
                    .any(|(_, it)| mentions(root, it, seen))
        }
        Value::Array(items) => items.iter().any(|it| mentions(root, it, seen)),
        _ => false,
    }
}

/// Values are no schemas, whatever they look like, and definitions are only where a reference leads.
fn is_note(keyword: &str) -> bool {
    NOTES.contains(&keyword) || keyword == "enum" || keyword == "const"
}

/// Why a page in the schema would not be found in a value. It can be in properties and in lists, where it is
/// clear which text is a page.
pub(crate) fn unclear(root: &Value) -> Option<String> {
    look(root, root, &mut BTreeSet::new())
}

fn look(
    root: &Value,
    schema: &Value,
    seen: &mut BTreeSet<String>,
) -> Option<String> {
    if let Some((reference, target)) = target(root, schema)
        && seen.insert(reference.to_string())
        && let Some(why) = look(root, target, seen)
    {
        return Some(why);
    }
    let fields = schema.as_object()?;
    if schema["format"] == PAGE && !is_page(schema) {
        return Some("a page has to be a string".to_string());
    }
    fields
        .iter()
        .find_map(|(keyword, inner)| match keyword.as_str() {
            "properties" => {
                let inner = inner.as_object().into_iter().flatten();
                inner.into_iter().find_map(|(_, it)| look(root, it, seen))
            }
            "items" | "additionalProperties" if !inner.is_array() => {
                look(root, inner, seen)
            }
            keyword if is_note(keyword) => None,
            keyword => mentions(root, inner, &mut BTreeSet::new())
                .then(|| format!("a page cannot be inside of {keyword}")),
        })
}

/// Puts the default ones where no page is said.
pub(crate) fn fill(schema: &Value, input: &mut Value) {
    fill_in(schema, schema, input);
}

fn fill_in(root: &Value, schema: &Value, value: &mut Value) {
    let schema = resolved(root, schema);
    match value {
        Value::Object(fields) => {
            let known = schema["properties"].as_object();
            for (name, of) in known.into_iter().flatten() {
                let default = || {
                    let inner = resolved(root, of);
                    // It can be beside a reference too.
                    let default = of.get("default").or_else(|| inner.get("default"));
                    default.filter(|_| is_page(inner)).cloned()
                };
                if !fields.contains_key(name)
                    && let Some(default) = default()
                {
                    fields.insert(name.clone(), default);
                }
            }
            for (name, value) in fields {
                fill_in(root, schema_of(schema, known, name), value);
            }
        }
        Value::Array(items) => {
            for item in items {
                fill_in(root, &schema["items"], item);
            }
        }
        _ => {}
    }
}

fn schema_of<'a>(
    schema: &'a Value,
    known: Option<&'a Map<String, Value>>,
    name: &str,
) -> &'a Value {
    let own = known.and_then(|it| it.get(name));
    own.unwrap_or(&schema["additionalProperties"])
}

/// The pages that the input names, each with the property of the input where it is.
pub(crate) fn pages_in(schema: &Value, input: &Value) -> Vec<(String, String)> {
    let root = resolved(schema, schema);
    let known = root["properties"].as_object();
    let mut found = Vec::new();
    for (property, value) in input.as_object().into_iter().flatten() {
        let mut names = Vec::new();
        add_pages(schema, schema_of(root, known, property), value, &mut names);
        found.extend(names.into_iter().map(|it| (property.clone(), it)));
    }
    found
}

fn add_pages(root: &Value, schema: &Value, value: &Value, names: &mut Vec<String>) {
    let schema = resolved(root, schema);
    match value {
        Value::String(name) if is_page(schema) => names.push(name.clone()),
        Value::Object(fields) => {
            let known = schema["properties"].as_object();
            for (name, value) in fields {
                add_pages(root, schema_of(schema, known, name), value, names);
            }
        }
        Value::Array(items) => {
            for item in items {
                add_pages(root, &schema["items"], item, names);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn pages_are_found_wherever_the_schema_has_them() {
        let schema = json!({
            "type": "object",
            "properties": {
                "one": { "type": "string", "format": "page" },
                "text": { "type": "string" },
                "more": { "type": "array", "items": { "$ref": "#/$defs/page" } },
                "deep": { "type": "object", "properties": {
                    "page": { "$ref": "#/$defs/page", "default": "deep.mdx" },
                    "inner": { "$ref": "#" }
                } },
                "named": { "type": "object", "additionalProperties": { "$ref": "#/$defs/page" } },
                "usual": { "type": "string", "format": "page", "default": "usual.mdx" }
            },
            "$defs": { "page": { "type": "string", "format": "page" } }
        });
        assert!(has_page(&schema));
        assert_eq!(unclear(&schema), None);
        let mut input = json!({ "one": "a.mdx", "text": "b.mdx", "more": ["c.mdx", "d.mdx"],
            "deep": { "inner": { "one": "e.mdx", "usual": "f.mdx" } }, "named": { "x": "g.mdx" },
            "unknown": "h.mdx" });
        fill(&schema, &mut input);
        assert_eq!(input["usual"], "usual.mdx");
        assert_eq!(input["deep"]["page"], "deep.mdx");
        let mut found = pages_in(&schema, &input);
        found.sort();
        let found: Vec<_> =
            found.iter().map(|(at, it)| format!("{at} {it}")).collect();
        assert_eq!(
            found,
            [
                "deep deep.mdx",
                "deep e.mdx",
                "deep f.mdx",
                "more c.mdx",
                "more d.mdx",
                "named g.mdx",
                "one a.mdx",
                "usual usual.mdx"
            ]
        );
    }

    #[test]
    fn a_page_that_could_be_missed_is_refused() {
        let page = json!({ "type": "string", "format": "page" });
        let of = |schema: Value| {
            unclear(&json!({ "type": "object", "properties": { "a": schema },
                "$defs": { "page": page } }))
        };
        let refused = Some("a page cannot be inside of anyOf".to_string());
        assert_eq!(of(json!({ "anyOf": [page, { "type": "null" }] })), refused);
        assert_eq!(
            of(json!({ "anyOf": [{ "$ref": "#/$defs/page" }] })),
            refused
        );
        assert_eq!(of(json!({ "anyOf": [{ "type": "string" }] })), None);
        let number = of(json!({ "type": "integer", "format": "page" }));
        assert_eq!(number.as_deref(), Some("a page has to be a string"));
        assert_eq!(
            of(json!({ "type": ["string", "null"], "format": "page" })),
            None
        );
        // A property can have such a name.
        let named = json!({ "type": "object", "properties": { "format": { "const": "page" } } });
        assert_eq!(of(named.clone()), None);
        assert!(!has_page(&named));
    }
}
