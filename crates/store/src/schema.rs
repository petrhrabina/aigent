//! A kind of records: its JSON Schema, and the view with a column for each property of it.

use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use domain::{BackendError, Result};
use jsonschema::{ValidationError, Validator};
use serde_json::Value;

/// The columns that the view of each kind has besides those of its schema.
const OWN_COLUMNS: [&str; 3] = ["workspace", "project", "key"];

/// The names of tables and views of the application, also of those that are only planned: a kind
/// with such a name would stop the migration that makes them.
const TAKEN: [&str; 14] = [
    "project",
    "projects",
    "record",
    "run",
    "run_step",
    "runs",
    "schema",
    "thread_meta",
    "threads",
    "ui_state",
    "workflow",
    "workspace",
    "workspaces",
    "worktree",
];

/// A kind of records, which can be written and read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kind {
    /// The name of its view.
    pub name: String,
    /// The columns of the view, those of the schema in the order of the alphabet.
    pub columns: Vec<String>,
}

/// The schemas that hold now, by their kinds.
#[derive(Default)]
pub(crate) struct Schemas(Mutex<BTreeMap<String, Arc<Schema>>>);

impl Schemas {
    pub(crate) fn get(&self, kind: &str) -> Option<Arc<Schema>> {
        self.lock().get(kind).cloned()
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Arc<Schema>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) struct Schema {
    pub(crate) kind: Kind,
    /// As it is written, without spaces around.
    pub(crate) text: String,
    value: Value,
    validator: Validator,
}

impl Schema {
    pub(crate) fn new(name: &str, text: &str) -> Result<Self> {
        let refused = |reason: String| {
            BackendError::refused(format!(
                "The schema {name}.json cannot be used: {reason}"
            ))
        };
        check_name(name).map_err(refused)?;
        let value: Value = serde_json::from_str(text)
            .map_err(|error| refused(error.to_string()))?;
        // References to other files are not followed.
        let validator = jsonschema::options()
            .should_validate_formats(true)
            .build(&value)
            .map_err(|error| refused(describe(&error)))?;
        if value["type"] != "object" {
            return Err(refused(
                r#"its root has to say "type": "object""#.to_string(),
            ));
        }
        let properties = value["properties"].as_object();
        let Some(properties) = properties.filter(|it| !it.is_empty()) else {
            return Err(refused(
                r#"its root needs "properties", they are the columns"#.to_string(),
            ));
        };
        let columns = columns(properties.keys()).map_err(refused)?;
        Ok(Self {
            kind: Kind {
                name: name.to_string(),
                columns,
            },
            text: text.trim().to_string(),
            value,
            validator,
        })
    }

    pub(crate) fn value(&self) -> &Value {
        &self.value
    }

    /// Why `data` cannot be a record of this kind, `None` when they can.
    pub(crate) fn problem(&self, data: &Value) -> Option<String> {
        let problems: Vec<_> = self
            .validator
            .iter_errors(data)
            .map(|error| describe(&error))
            .collect();
        (!problems.is_empty()).then(|| problems.join("; "))
    }

    /// The statement that makes its view.
    pub(crate) fn view(&self) -> String {
        let columns = &self.kind.columns;
        let names: Vec<_> = columns.iter().map(|name| quoted(name)).collect();
        let values: Vec<_> = columns[OWN_COLUMNS.len()..]
            .iter()
            .map(|name| format!("data ->> {}", path_of(name)))
            .collect();
        format!(
            "CREATE VIEW {} ({}) AS SELECT {}, {} FROM record \
             WHERE kind = '{}' AND workspace IS NOT NULL",
            quoted(&self.kind.name),
            names.join(", "),
            OWN_COLUMNS.join(", "),
            values.join(", "),
            self.kind.name,
        )
    }
}

/// The name of a kind goes to SQL as it is, also to that of the user, so it needs no quotes there.
fn check_name(name: &str) -> std::result::Result<(), String> {
    let is_plain = name.starts_with(|it: char| it.is_ascii_lowercase())
        && name
            .chars()
            .all(|it| it.is_ascii_lowercase() || it.is_ascii_digit() || it == '_');
    if !is_plain {
        return Err(
            "the name of the file is the name of the kind. It can have only small letters without \
             accents, digits and underscores, and begins with a letter"
                .to_string(),
        );
    }
    if TAKEN.contains(&name) || name.starts_with("sqlite_") {
        return Err(format!(
            "the name {name} belongs to the application, take another one"
        ));
    }
    Ok(())
}

/// A property can have almost any name, it is always in quotes.
fn columns<'a>(
    properties: impl Iterator<Item = &'a String>,
) -> std::result::Result<Vec<String>, String> {
    let mut columns: Vec<_> = OWN_COLUMNS.map(str::to_string).into();
    // SQLite does not tell `Name` from `name`.
    let mut known: HashSet<_> = columns.iter().cloned().collect();
    for name in properties {
        if name.is_empty() || name.contains('\0') {
            return Err(format!("a column cannot have the name {name:?}"));
        }
        if !known.insert(name.to_ascii_lowercase()) {
            return Err(
                match OWN_COLUMNS.iter().find(|it| it.eq_ignore_ascii_case(name)) {
                    Some(own) => format!(
                        "it cannot have the property {name:?}, each kind has the column {own} \
                         already"
                    ),
                    None => format!(
                        "it has the property {name:?} twice, SQL does not tell small letters from \
                         capital ones"
                    ),
                },
            );
        }
        columns.push(name.clone());
    }
    Ok(columns)
}

/// A name in SQL.
pub(crate) fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// The path to a property as a text in SQL. In quotes, the name is written as in JSON.
fn path_of(property: &str) -> String {
    format!(
        "'$.{}'",
        Value::from(property).to_string().replace('\'', "''")
    )
}

/// What is wrong and where, the root has no path.
fn describe(error: &ValidationError<'_>) -> String {
    match error.instance_path().as_str() {
        "" => error.to_string(),
        path => format!("{path}: {error}"),
    }
}
