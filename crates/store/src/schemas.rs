//! The schemas of kinds as files, `<kind>.json`, and how the database follows them.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
    sync::Arc,
};

use domain::{BackendError, Listing, Result, SchemaInfo};
use rusqlite::Connection;
use serde_json::Value;

use crate::{
    database::Store,
    fault::Attempt,
    migrations::{STEPS, migrate},
    schema::{Kind, Schema, quoted},
    views::ViewsChanged,
};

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
    /// The JSON Schema of a kind, `None` when there is none that can be used.
    #[must_use]
    pub fn schema(&self, kind: &str) -> Option<Value> {
        self.schemas().get(kind).map(|it| it.value().clone())
    }

    /// All that can be used, by their names.
    #[must_use]
    pub fn known_schemas(&self) -> Vec<SchemaInfo> {
        let schemas = self.schemas().lock();
        let schemas = schemas.iter().map(|(name, schema)| SchemaInfo {
            name: name.clone(),
            schema: schema.value().clone(),
        });
        schemas.collect()
    }

    /// Makes the kinds of records those of the files `<kind>.json` in `folder`, from now on. A problem
    /// is what the user should know:
    ///
    /// - A schema that cannot be used. When there was a good one before, that one holds.
    /// - Records that no longer fit after their schema has changed. They stay and are read as they are.
    /// - Records of a kind that has no schema any more. They stay, but no query reaches them until it
    ///   comes back.
    ///
    /// # Errors
    ///
    /// Fails when the folder or the database cannot be read. One schema that cannot be is only a
    /// problem of the listing.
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
        self.tell(&ViewsChanged::everywhere(changed.into_iter().chain(gone)));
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
                let of = key.map_or_default(|key| format!("{key}: "));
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
