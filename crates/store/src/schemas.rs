//! The kinds of records. Each has a JSON Schema in a file, `<kind>.json`, and by it a view with a
//! column for each property.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs, io,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use domain::{BackendError, Listing, Result};
use jsonschema::{ValidationError, Validator};
use rusqlite::Connection;
use serde_json::Value;

use crate::{
    database::Store,
    fault::Attempt,
    migrations::{STEPS, migrate},
    views::ViewsChanged,
};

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

    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Arc<Schema>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) struct Schema {
    kind: Kind,
    /// As it is written, without spaces around.
    text: String,
    validator: Validator,
}

impl Schema {
    fn new(name: &str, text: &str) -> Result<Self> {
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
            validator,
        })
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

    fn view(&self) -> String {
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
fn quoted(name: &str) -> String {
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

/// What the files say: the schemas that can be used, and the names of those that cannot.
struct Read {
    schemas: Vec<Schema>,
    broken: BTreeSet<String>,
    problems: Vec<BackendError>,
}

fn read(folder: &Path) -> io::Result<Read> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        let is_schema = path.extension().is_some_and(|it| it == "json");
        if is_schema && path.is_file() {
            paths.push(path);
        }
    }
    paths.sort();

    let mut read = Read {
        schemas: Vec::new(),
        broken: BTreeSet::new(),
        problems: Vec::new(),
    };
    for path in paths {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        // A file that an editor puts next to the one it saves.
        if name.starts_with('.') {
            continue;
        }
        let schema = fs::read_to_string(&path)
            .map_err(|cause| {
                let what = format!("The schema {name}.json could not be read");
                BackendError::failed(what, cause)
            })
            .and_then(|text| Schema::new(&name, &text));
        match schema {
            Ok(schema) => read.schemas.push(schema),
            Err(problem) => {
                read.broken.insert(name.into_owned());
                read.problems.push(problem);
            }
        }
    }
    Ok(read)
}

/// Leaves only those schemas whose view SQLite can make and read, also by a name without quotes.
fn keep_usable(read: &mut Read) -> Attempt<()> {
    let mut scratch = Connection::open_in_memory()?;
    migrate(&mut scratch, STEPS)?;
    for schema in std::mem::take(&mut read.schemas) {
        let name = &schema.kind.name;
        let attempt = scratch.execute_batch(&schema.view()).and_then(|()| {
            scratch.prepare(&format!("SELECT * FROM {name}")).map(drop)
        });
        match attempt {
            Ok(()) => read.schemas.push(schema),
            Err(cause) => {
                read.broken.insert(name.clone());
                read.problems.push(BackendError::failed(
                    format!(
                        "The schema {name}.json cannot be used, a query could not read {name}"
                    ),
                    cause,
                ));
            }
        }
    }
    Ok(())
}

/// Makes the views in `wanted` those of the database. Says which kinds have another schema, and
/// which are gone.
fn update_views(
    connection: &Connection,
    wanted: &[(String, String, String)],
    broken: &BTreeSet<String>,
) -> Attempt<(BTreeSet<String>, BTreeSet<String>)> {
    let mut changed = BTreeSet::new();
    for (name, schema, view) in wanted {
        let (known, made): (Option<String>, Option<String>) = connection.query_row(
            "SELECT (SELECT schema FROM schema WHERE kind = ?1),
                    (SELECT sql FROM sqlite_schema WHERE type = 'view' AND name = ?1)",
            [name],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if known.as_ref() == Some(schema) && made.as_ref() == Some(view) {
            continue;
        }
        connection.execute_batch(&format!(
            "DROP VIEW IF EXISTS {};\n{view}",
            quoted(name)
        ))?;
        connection.execute(
            "INSERT INTO schema (kind, schema) VALUES (?1, ?2)
             ON CONFLICT (kind) DO UPDATE SET schema = excluded.schema",
            [name, schema],
        )?;
        changed.insert(name.clone());
    }

    let mut gone = BTreeSet::new();
    let known = stored(connection)?;
    for name in known.into_iter().map(|(name, _)| name) {
        let is_wanted = wanted.iter().any(|(wanted, ..)| *wanted == name);
        if is_wanted || broken.contains(&name) {
            continue;
        }
        connection
            .execute_batch(&format!("DROP VIEW IF EXISTS {}", quoted(&name)))?;
        connection.execute("DELETE FROM schema WHERE kind = ?1", [&name])?;
        gone.insert(name);
    }
    Ok((changed, gone))
}

/// The names and the texts of the schemas by which the views were made.
fn stored(connection: &Connection) -> rusqlite::Result<Vec<(String, String)>> {
    connection
        .prepare("SELECT kind, schema FROM schema ORDER BY kind")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

impl Store {
    /// Makes the kinds of records those of the files `<kind>.json` in `folder`, from now on. A problem
    /// is what the user should know:
    ///
    /// - A schema that cannot be used. When there was a good one before, that one holds.
    /// - Records that no longer fit after their schema has changed. They stay and are read as they are.
    /// - Records of a kind that has no schema any more. They stay, but no query reaches them until it
    ///   comes back.
    pub fn load_schemas(&self, folder: &Path) -> Result<Listing<Kind>> {
        let what_failed =
            format!("The schemas in {} could not be loaded", folder.display());
        // Two at once would end with the views of one and the schemas of the other.
        let mut current = self.schemas().lock();
        let mut read = read(folder)
            .map_err(|cause| BackendError::failed(what_failed.clone(), cause))?;
        keep_usable(&mut read).map_err(|fault| fault.told(what_failed.clone()))?;

        let wanted: Vec<_> = read
            .schemas
            .iter()
            .map(|it| (it.kind.name.clone(), it.text.clone(), it.view()))
            .collect();
        let broken = read.broken.clone();
        let (changed, gone) = self.write(&what_failed, move |transaction| {
            update_views(transaction, &wanted, &broken)
        })?;

        let mut schemas: BTreeMap<_, _> = read
            .schemas
            .into_iter()
            .map(|it| (it.kind.name.clone(), Arc::new(it)))
            .collect();
        let mut problems = read.problems;
        for (name, text) in self.read(&what_failed, stored)? {
            if !read.broken.contains(&name) {
                continue;
            }
            // It was good when it was stored, a newer version of the application can think otherwise.
            match Schema::new(&name, &text) {
                Ok(schema) => {
                    schemas.insert(name, Arc::new(schema));
                }
                Err(problem) => problems.push(problem),
            }
        }

        for name in &changed {
            let unfit = self.read(&what_failed, |connection| {
                unfit_records(connection, &schemas[name])
            })?;
            problems.extend(unfit);
        }
        problems.extend(self.read(&what_failed, |connection| {
            records_without_schema(connection, &schemas)
        })?);

        let kinds = schemas.values().map(|it| it.kind.clone()).collect();
        *current = schemas;
        drop(current);
        self.tell(ViewsChanged::everywhere(changed.into_iter().chain(gone)));
        Ok(Listing {
            items: kinds,
            problems,
        })
    }
}

/// Says how many records do not fit the schema, and why the first of them does not.
fn unfit_records(
    connection: &Connection,
    schema: &Schema,
) -> rusqlite::Result<Option<BackendError>> {
    let name = &schema.kind.name;
    let (mut all, mut unfit, mut first) = (0, 0, None);
    let mut statement =
        connection.prepare("SELECT data, key FROM record WHERE kind = ?1")?;
    let mut rows = statement.query([name])?;
    while let Some(row) = rows.next()? {
        all += 1;
        let data: String = row.get(0)?;
        let problem = match serde_json::from_str(&data) {
            Ok(data) => schema.problem(&data),
            Err(error) => Some(error.to_string()),
        };
        if let Some(problem) = problem {
            unfit += 1;
            if first.is_none() {
                let key: Option<String> = row.get(1)?;
                let of = key.map(|key| format!("{key}: ")).unwrap_or_default();
                first = Some(format!("{of}{problem}"));
            }
        }
    }
    Ok(first.map(|first| {
        BackendError::refused(format!(
            "{unfit} of {all} records of {name} do not fit its new schema. They stay as they are. \
             The first: {first}"
        ))
    }))
}

fn records_without_schema(
    connection: &Connection,
    schemas: &BTreeMap<String, Arc<Schema>>,
) -> rusqlite::Result<Vec<BackendError>> {
    let mut problems = Vec::new();
    let mut statement =
        connection.prepare("SELECT kind, count(*) FROM record GROUP BY kind")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let (kind, count): (String, u64) = (row.get(0)?, row.get(1)?);
        if !schemas.contains_key(&kind) {
            problems.push(BackendError::refused(format!(
                "The schema {kind}.json is gone. Its records, {count} of them, stay, and pages read \
                 them again when it comes back"
            )));
        }
    }
    Ok(problems)
}
