//! A JSON Schema from the outside: whether a value fits it, and whether all values of one fit another.

use std::collections::BTreeSet;

use jsonschema::{Validator, error::ValidationErrorKind};
use serde_json::{Map, Value};

/// The format of a text that is the name of a page.
pub const PAGE: &str = "page";

pub(crate) struct Shape {
    pub(crate) name: String,
    pub(crate) value: Value,
    validator: Validator,
}

impl Shape {
    pub(crate) fn new(name: &str, value: Value) -> Result<Self, String> {
        let validator = jsonschema::options()
            .should_validate_formats(true)
            .build(&value)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            name: name.to_string(),
            value,
            validator,
        })
    }

    /// Where and why `value` does not fit. The place of a property that is missing is that where it would
    /// be. The values themselves are not in it, they are nobody's to read in a log.
    pub(crate) fn problems(&self, value: &Value) -> Vec<(String, String)> {
        self.validator
            .iter_errors(value)
            .map(|error| {
                let mut place = error.instance_path().as_str().to_string();
                if let ValidationErrorKind::Required {
                    property: Value::String(name),
                } = error.kind()
                {
                    place = format!("{place}/{name}");
                }
                (place, error.masked().to_string())
            })
            .collect()
    }

    /// The same as one text, `None` when it fits.
    pub(crate) fn problem(&self, value: &Value) -> Option<String> {
        let problems = self.problems(value);
        let texts: Vec<_> = problems
            .into_iter()
            .map(|(place, what)| match place.as_str() {
                "" => what,
                place => format!("{place}: {what}"),
            })
            .collect();
        (!texts.is_empty()).then(|| texts.join("; "))
    }

    pub(crate) fn properties(&self) -> impl Iterator<Item = &String> {
        properties(&self.value).into_iter().flat_map(Map::keys)
    }

    pub(crate) fn has(&self, property: &str) -> bool {
        self.properties().any(|it| it == property)
    }

    pub(crate) fn requires(&self, property: &str) -> bool {
        required(&self.value).any(|it| it == property)
    }

    pub(crate) fn required(&self) -> impl Iterator<Item = &str> {
        required(&self.value)
    }

    /// The types that a property can have, those of its items when it is a list and `of_items`. Empty
    /// when the schema does not say.
    pub(crate) fn types(&self, property: &str, of_items: bool) -> BTreeSet<String> {
        let of = |side: Side| types(side.schema).unwrap_or_default();
        let Ok(mut side) = self.side(property) else {
            return BTreeSet::new();
        };
        if of_items {
            let Some(items) = side.schema.get("items") else {
                return BTreeSet::new();
            };
            let Ok(resolved) = side.at(items) else {
                return BTreeSet::new();
            };
            side = resolved;
        }
        of(side)
    }

    fn side(&self, property: &str) -> Result<Side<'_>, String> {
        let known = properties(&self.value).and_then(|it| it.get(property));
        let known =
            known.ok_or_else(|| format!("{} has no {property}", self.name))?;
        Side {
            schema: known,
            root: &self.value,
        }
        .resolved()
    }
}

/// What is wrong with an input that is put together from the outputs of `sources`. Each of its
/// properties comes from the one source that has it, so:
///
/// - What the input requires has to be required by a source too, with the same type.
/// - What it does not require can be missing. When a source has it, the type has to be the same.
/// - Two sources with the same property would leave it to chance which one is meant.
///
/// Types are compared through objects and lists, and so are lists of allowed values. Limits, such as
/// `minimum` or `format` but for that of a page, are not: the value is checked by the whole schema before the step begins. A
/// keyword whose meaning depends on the value, such as `anyOf`, is refused where it would be compared.
pub(crate) fn join(sources: &[&Shape], input: &Shape) -> Vec<String> {
    let mut problems = Vec::new();
    for property in input.required().filter(|it| !input.has(it)) {
        problems.push(format!(
            "{} requires {property} and does not say what it is",
            input.name
        ));
    }
    for property in input.properties() {
        let with: Vec<_> = sources.iter().filter(|it| it.has(property)).collect();
        let source = match with[..] {
            [] if input.requires(property) => {
                let names: Vec<_> =
                    sources.iter().map(|it| it.name.as_str()).collect();
                problems
                    .push(format!("{property} is not in {}", names.join(" or in ")));
                continue;
            }
            [] => continue,
            [one] => one,
            [first, second, ..] => {
                problems.push(format!(
                    "{property} is in more of the inputs, in {} and {}",
                    first.name, second.name
                ));
                continue;
            }
        };
        problems.extend(compare(source, input, property).err());
    }
    problems
}

/// Whether the property of `input` can come from `source`, which has it too.
fn compare(source: &Shape, input: &Shape, property: &str) -> Result<(), String> {
    if input.requires(property) && !source.requires(property) {
        return Err(format!("{property} can be missing in {}", source.name));
    }
    let given = source.side(property);
    let compared = given.and_then(|given| fits(given, input.side(property)?, 0));
    compared.map_err(|reason| match reason.strip_prefix('/') {
        Some(inside) => format!("{property}/{inside}"),
        None => format!("{property}: {reason}"),
    })
}

/// Whether `source` can give a part of `input`. The rest of it can come from `others`, which are taken
/// already, each with the id of its step. What nobody gives yet is told by [`join`].
pub(crate) fn gives(
    source: &Shape,
    input: &Shape,
    others: &[(&str, &Shape)],
) -> Result<(), String> {
    let mut is_of_use = false;
    for property in input.properties().filter(|it| source.has(it)) {
        if let Some((id, _)) = others.iter().find(|(_, it)| it.has(property)) {
            return Err(format!("{property} comes from {id} already"));
        }
        compare(source, input, property)?;
        is_of_use = true;
    }
    if is_of_use {
        Ok(())
    } else {
        Err(format!(
            "{} has nothing of what {} takes",
            source.name, input.name
        ))
    }
}

/// Only for people, or the place of other schemas.
pub(crate) const NOTES: [&str; 11] = [
    "$comment",
    "$defs",
    "$id",
    "$schema",
    "default",
    "definitions",
    "deprecated",
    "description",
    "examples",
    "readOnly",
    "title",
];

/// They are not compared, the value itself is checked before the step.
const LIMITS: [&str; 16] = [
    "contentEncoding",
    "contentMediaType",
    "exclusiveMaximum",
    "exclusiveMinimum",
    "format",
    "maxItems",
    "maxLength",
    "maxProperties",
    "maximum",
    "minItems",
    "minLength",
    "minProperties",
    "minimum",
    "multipleOf",
    "pattern",
    "uniqueItems",
];

const COMPARED: [&str; 7] = [
    "additionalProperties",
    "const",
    "enum",
    "items",
    "properties",
    "required",
    "type",
];

/// Deeper than this is only a schema that has itself inside.
pub(crate) const DEEPEST: usize = 24;

/// A part of a schema with the whole of it, where its references lead.
#[derive(Clone, Copy)]
struct Side<'a> {
    schema: &'a Value,
    root: &'a Value,
}

impl<'a> Side<'a> {
    fn at(self, schema: &'a Value) -> Result<Self, String> {
        Side { schema, ..self }.resolved()
    }

    fn resolved(mut self) -> Result<Self, String> {
        for _ in 0..DEEPEST {
            let Some(reference) = self.schema.get("$ref") else {
                return Ok(self);
            };
            let fields = self.schema.as_object().into_iter().flat_map(Map::keys);
            let beside = fields
                .filter(|it| *it != "$ref" && !NOTES.contains(&it.as_str()))
                .count();
            let target = reference
                .as_str()
                .and_then(|it| it.strip_prefix('#'))
                .filter(|_| beside == 0)
                .and_then(|it| self.root.pointer(it));
            self.schema = target
                .ok_or_else(|| format!("the reference {reference} is not clear"))?;
        }
        Err("a reference leads to itself".to_string())
    }

    /// Whether every value fits it.
    fn is_open(self) -> bool {
        match self.schema {
            Value::Bool(is_open) => *is_open,
            Value::Object(fields) => {
                fields.keys().all(|it| NOTES.contains(&it.as_str()))
            }
            _ => false,
        }
    }

    fn check_clear(self) -> Result<(), String> {
        let Some(fields) = self.schema.as_object() else {
            return Err("no value fits it".to_string());
        };
        let unclear = fields.keys().find(|it| {
            let it = it.as_str();
            !NOTES.contains(&it) && !LIMITS.contains(&it) && !COMPARED.contains(&it)
        });
        match unclear {
            Some(keyword) => Err(format!(
                "{keyword} cannot be compared, say the type by type, properties and items"
            )),
            None => Ok(()),
        }
    }

    fn values(self) -> Option<Vec<&'a Value>> {
        let one = self.schema.get("const").map(|it| vec![it]);
        let more = self.schema.get("enum").and_then(Value::as_array);
        one.or_else(|| more.map(|it| it.iter().collect()))
    }
}

/// Whether what is `given` can be `wanted`. The error begins by the place inside, if it is inside.
fn fits(given: Side, wanted: Side, depth: usize) -> Result<(), String> {
    if wanted.is_open()
        || (given.schema == wanted.schema && given.root == wanted.root)
    {
        return Ok(());
    }
    if depth > DEEPEST {
        return Err("it has itself inside, that cannot be compared".to_string());
    }
    wanted.check_clear()?;
    if given.is_open() {
        return Err("it can be anything, its schema has to say a type".to_string());
    }
    given.check_clear()?;
    if wanted.schema["format"] == PAGE && given.schema["format"] != PAGE {
        return Err(
            "it is a text, and a page is wanted, which only the input of a run has"
                .to_string(),
        );
    }

    let unknown = || "its schema does not say a type".to_string();
    let given_types = types(given.schema).ok_or_else(unknown)?;
    let wanted_types = types(wanted.schema).ok_or_else(unknown)?;
    let is_wanted = |it: &String| {
        wanted_types.contains(it)
            || (it == "integer" && wanted_types.contains("number"))
    };
    if !given_types.iter().all(is_wanted) {
        let list = |it: &BTreeSet<String>| {
            it.iter().cloned().collect::<Vec<_>>().join(" or ")
        };
        return Err(format!(
            "it is {}, and {} is wanted",
            list(&given_types),
            list(&wanted_types)
        ));
    }
    if let Some(allowed) = wanted.values() {
        let is_allowed = given
            .values()
            .is_some_and(|it| it.iter().all(|it| allowed.contains(it)));
        if !is_allowed {
            return Err("it can have a value that is not allowed".to_string());
        }
        return Ok(());
    }
    if given_types.contains("object") {
        objects(given, wanted, depth)?;
    }
    if given_types.contains("array")
        && let Some(wanted_items) = wanted.schema.get("items")
    {
        let wanted_items = wanted.at(wanted_items)?;
        if !wanted_items.is_open() {
            let items = given
                .schema
                .get("items")
                .ok_or("it does not say its items")?;
            inside("items", fits(given.at(items)?, wanted_items, depth + 1))?;
        }
    }
    Ok(())
}

fn objects(given: Side, wanted: Side, depth: usize) -> Result<(), String> {
    let nothing = Map::new();
    let given_properties = properties(given.schema).unwrap_or(&nothing);
    let wanted_properties = properties(wanted.schema).unwrap_or(&nothing);
    for name in required(wanted.schema) {
        if !given_properties.contains_key(name) {
            return Err(format!("/{name}: it is missing"));
        }
        if !required(given.schema).any(|it| it == name) {
            return Err(format!("/{name}: it can be missing"));
        }
    }
    for (name, part) in wanted_properties {
        if let Some(own) = given_properties.get(name) {
            let (own, part) = (given.at(own)?, wanted.at(part)?);
            inside(name, fits(own, part, depth + 1))?;
        }
    }
    match wanted.schema.get("additionalProperties") {
        None | Some(Value::Bool(true)) => Ok(()),
        Some(Value::Bool(false)) => {
            let more = given_properties
                .keys()
                .find(|it| !wanted_properties.contains_key(*it));
            if let Some(name) = more {
                return Err(format!("/{name}: it is not allowed there"));
            }
            match given.schema.get("additionalProperties") {
                Some(Value::Bool(false)) => Ok(()),
                _ => Err("it can have more properties than are allowed".to_string()),
            }
        }
        Some(_) => Err("a schema in additionalProperties cannot be compared".into()),
    }
}

fn inside(name: &str, compared: Result<(), String>) -> Result<(), String> {
    compared.map_err(|reason| {
        if reason.starts_with('/') {
            format!("/{name}{reason}")
        } else {
            format!("/{name}: {reason}")
        }
    })
}

fn properties(schema: &Value) -> Option<&Map<String, Value>> {
    schema.get("properties")?.as_object()
}

fn required(schema: &Value) -> impl Iterator<Item = &str> {
    let names = schema.get("required").and_then(Value::as_array);
    names.into_iter().flatten().filter_map(Value::as_str)
}

/// By `type`, or by the values that are allowed.
fn types(schema: &Value) -> Option<BTreeSet<String>> {
    match schema.get("type") {
        Some(Value::String(name)) => return Some([name.clone()].into()),
        Some(Value::Array(names)) => {
            let names = names.iter().filter_map(Value::as_str);
            return Some(names.map(str::to_string).collect());
        }
        _ => {}
    }
    let one = schema.get("const").map(std::slice::from_ref);
    let more = schema.get("enum").and_then(Value::as_array);
    let values = one.or(more.map(Vec::as_slice))?;
    Some(values.iter().map(|it| type_of(it).to_string()).collect())
}

fn type_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(number) if number.is_f64() => "number",
        Value::Number(_) => "integer",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn shape(name: &str, value: Value) -> Shape {
        Shape::new(name, value).unwrap()
    }

    /// A schema with the only property `a`, which is required.
    fn with(property: &Value) -> Value {
        json!({ "type": "object", "properties": { "a": property }, "required": ["a"] })
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "it is a table of cases and one loop over them"
    )]
    fn a_property_is_compared_by_its_type() {
        let list = |items: Value| json!({ "type": "array", "items": items });
        let object = |properties: Value, required: Value| json!({ "type": "object", "properties": properties, "required": required });
        let text = json!({ "type": "string" });
        let whole = json!({ "type": "integer" });
        let number = json!({ "type": "number" });
        let nested = object(json!({ "b": text }), json!(["b"]));
        let closed = json!({ "type": "object", "properties": { "b": text },
            "required": ["b"], "additionalProperties": false });
        let either = json!({ "anyOf": [text, whole] });

        // What is given, what is wanted, and a part of the problem.
        let cases = [
            (text.clone(), text.clone(), None),
            (text.clone(), json!({}), None),
            (text.clone(), json!(true), None),
            (either.clone(), json!({ "title": "Anything" }), None),
            (whole.clone(), number.clone(), None),
            (
                number.clone(),
                whole.clone(),
                Some("a: it is number, and integer is wanted"),
            ),
            (text.clone(), number, Some("string")),
            (
                json!({ "type": ["string", "null"] }),
                text.clone(),
                Some("it is null or string"),
            ),
            (text.clone(), json!({ "type": ["string", "null"] }), None),
            // Limits are left to the check of the value.
            (
                text.clone(),
                json!({ "type": "string", "format": "date", "minLength": 3 }),
                None,
            ),
            (
                json!({ "enum": ["x"] }),
                json!({ "enum": ["x", "y"] }),
                None,
            ),
            (
                json!({ "const": "z" }),
                json!({ "enum": ["x", "y"] }),
                Some("not allowed"),
            ),
            (
                text.clone(),
                json!({ "type": "string", "enum": ["x"] }),
                Some("not allowed"),
            ),
            (json!({ "enum": ["x", "y"] }), text.clone(), None),
            (list(text.clone()), list(text.clone()), None),
            (
                list(whole.clone()),
                list(text.clone()),
                Some("a/items: it is integer"),
            ),
            (
                json!({ "type": "array" }),
                list(text.clone()),
                Some("does not say its items"),
            ),
            (list(text.clone()), json!({ "type": "array" }), None),
            (nested.clone(), nested.clone(), None),
            (nested.clone(), json!({ "type": "object" }), None),
            (
                json!({ "type": "object" }),
                nested.clone(),
                Some("a/b: it is missing"),
            ),
            (
                object(json!({ "b": text }), json!([])),
                nested.clone(),
                Some("a/b: it can be missing"),
            ),
            (
                list(object(json!({ "b": whole }), json!(["b"]))),
                list(nested.clone()),
                Some("a/items/b: it is integer"),
            ),
            (closed.clone(), nested.clone(), None),
            (nested.clone(), closed, Some("more properties")),
            // It is not clear.
            (
                either.clone(),
                text.clone(),
                Some("anyOf cannot be compared"),
            ),
            (
                text.clone(),
                either.clone(),
                Some("anyOf cannot be compared"),
            ),
            (either.clone(), either, Some("anyOf")),
            (json!({}), text.clone(), Some("can be anything")),
            (json!({ "minLength": 1 }), text, Some("does not say a type")),
            (
                json!({ "type": "object", "patternProperties": {} }),
                nested,
                Some("patternProperties"),
            ),
        ];
        for (given, wanted, problem) in cases {
            let found = join(
                &[&shape("given", with(&given))],
                // The root is another one, so equal parts are really compared.
                &shape("wanted", {
                    let mut wanted = with(&wanted);
                    wanted["title"] = json!("Wanted");
                    wanted
                }),
            );
            let case = format!("{given} to {wanted}: {found:?}");
            match problem {
                Some(part) => {
                    assert!(found.len() == 1 && found[0].contains(part), "{case}");
                }
                None => assert!(found.is_empty(), "{case}"),
            }
        }
    }

    #[test]
    fn references_are_followed_inside_of_a_schema() {
        let referring = |target: Value| {
            json!({ "type": "object", "required": ["a"],
                "properties": { "a": { "$ref": "#/$defs/it", "title": "A" } },
                "$defs": { "it": target } })
        };
        let text = shape("text", referring(json!({ "type": "string" })));
        let plain = shape("plain", with(&json!({ "type": "string" })));
        let number = shape("number", referring(json!({ "type": "number" })));
        assert_eq!(join(&[&text], &plain), [] as [std::string::String; 0]);
        assert_eq!(join(&[&plain], &text), [] as [std::string::String; 0]);
        assert!(join(&[&text], &number)[0].contains("string"));

        let tree = |title: &str| {
            let target = json!({ "type": "object", "title": title,
                "properties": { "next": { "$ref": "#/$defs/it" } } });
            shape(title, referring(target))
        };
        // Of the same schema it is clear, two of them could be compared for ever.
        assert_eq!(
            join(&[&tree("a")], &tree("a")),
            [] as [std::string::String; 0]
        );
        assert!(join(&[&tree("a")], &tree("b"))[0].contains("itself inside"));
    }

    #[test]
    fn an_input_is_put_together_from_more_sources() {
        let properties = |names: &[&str], required: &[&str]| {
            let properties: Map<_, _> = names
                .iter()
                .map(|it| (it.to_string(), json!({ "type": "string" })))
                .collect();
            json!({ "type": "object", "properties": properties, "required": required })
        };
        let first = shape("first", properties(&["a", "b", "c"], &["a", "b"]));
        let second = shape("second", properties(&["b", "d"], &["b", "d"]));
        let problems = |names: &[&str], required: &[&str]| {
            let input = shape("input", properties(names, required));
            join(&[&first, &second], &input).join("; ")
        };
        assert_eq!(problems(&["a", "d"], &["a", "d"]), "");
        // Nobody has it and nobody has to.
        assert_eq!(problems(&["a", "e"], &["a"]), "");
        assert_eq!(problems(&["c"], &[]), "");
        assert_eq!(problems(&["c"], &["c"]), "c can be missing in first");
        assert_eq!(problems(&["e"], &["e"]), "e is not in first or in second");
        assert_eq!(
            problems(&["b"], &["b"]),
            "b is in more of the inputs, in first and second"
        );
        assert!(problems(&["a"], &["x"]).contains("does not say what it is"));
    }

    #[test]
    fn a_problem_of_a_value_does_not_tell_the_value() {
        let shape =
            shape("day", with(&json!({ "type": "string", "format": "date" })));
        assert_eq!(shape.problem(&json!({ "a": "2026-12-29" })), None);
        let problem = shape.problem(&json!({ "a": "secret" })).unwrap();
        assert!(problem.starts_with("/a: "), "{problem}");
        assert!(!problem.contains("secret"), "{problem}");
    }
}
