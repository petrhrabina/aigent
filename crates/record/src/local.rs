//! The records in the database of the application.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use db::{Changed, Database};
use project::ProjectId;
use rusqlite::{Connection, OptionalExtension, params};

use crate::schema::Schemas;
use crate::{Error, Owner, Queries, Record, Which};

/// Those of the person who runs the application. Copies are the same ones, with the same schemas.
#[derive(Clone)]
pub struct Records {
    database: Database,
    schemas: Arc<Schemas>,
}

impl Records {
    /// Over the tables of the database. No kind can be written until
    /// [`load_schemas`](Self::load_schemas).
    #[must_use]
    pub fn new(database: Database) -> Self {
        Self {
            database,
            schemas: Arc::default(),
        }
    }

    pub(crate) fn database(&self) -> &Database {
        &self.database
    }

    pub(crate) fn schemas(&self) -> &Schemas {
        &self.schemas
    }

    /// Opens the database for the queries of a page of `owner`.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be opened.
    pub fn queries(&self, owner: Owner) -> Result<Queries, Error> {
        let connection = self.database.connect_to_read()?;
        Ok(Queries::over(connection, owner)?)
    }

    /// Writes all of `records` in one step, or none of them when one cannot be written.
    ///
    /// # Errors
    ///
    /// [`Error::NoSchema`], [`Error::NoWorkspace`], [`Error::Unfit`] or [`Error::SameKey`] when a
    /// record cannot be one, [`Error::Database`] when they cannot be written.
    pub fn write(&self, records: Vec<Record>) -> Result<(), Error> {
        let mut keys = HashSet::new();
        for (index, record) in records.iter().enumerate() {
            let Record {
                kind, owner, key, ..
            } = record;
            let schema = self
                .schemas
                .get(kind)
                .ok_or_else(|| Error::NoSchema(kind.clone()))?;
            let place = || {
                let key = key.as_ref().map(|key| format!(" ({key})"));
                format!("record {}{} of {kind}", index + 1, key.unwrap_or_default())
            };
            if let Some(problem) = schema.problem(&record.data) {
                return Err(Error::Unfit {
                    place: place(),
                    problem,
                });
            }
            // The second would replace the first and nobody would know.
            if key.is_some() && !keys.insert((kind, owner, key)) {
                return Err(Error::SameKey(place()));
            }
        }

        let mut changes: Vec<Changed> = Vec::new();
        for record in &records {
            let workspace = Some(record.owner.workspace.to_string());
            let change = changes.iter_mut().find(|it| it.workspace == workspace);
            match change {
                Some(change) => {
                    if !change.views.contains(&record.kind) {
                        change.views.insert(record.kind.clone());
                    }
                }
                None => changes.push(Changed {
                    views: [record.kind.clone()].into(),
                    workspace,
                }),
            }
        }
        self.database
            .write(move |transaction| insert(transaction, &records))?;
        for change in changes {
            self.database.tell(&change);
        }
        Ok(())
    }

    /// Removes records and says how many there were. A kind without a schema has them too.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be written.
    pub fn remove(
        &self,
        kind: &str,
        owner: &Owner,
        which: Which,
    ) -> Result<usize, Error> {
        let (of, project) = (kind.to_string(), owner.project.clone());
        let workspace = owner.workspace.clone();
        let key = match which {
            Which::All => None,
            Which::Key(key) => Some(key.to_string()),
        };
        let count = self.database.write(move |it| {
            let project = project.as_ref().map(ProjectId::as_str);
            let count = it.execute(
                "DELETE FROM record
                 WHERE kind = ?1 AND workspace = ?2 AND project IS ?3
                     AND (?4 IS NULL OR key = ?4)",
                params![of, workspace.as_str(), project, key],
            )?;
            Ok::<_, Error>(count)
        })?;
        if count > 0 {
            self.database.tell(&Changed {
                views: [kind.to_string()].into(),
                workspace: Some(owner.workspace.to_string()),
            });
        }
        Ok(count)
    }
}

fn insert(connection: &Connection, records: &[Record]) -> Result<(), Error> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let now = u64::try_from(now).unwrap_or(u64::MAX);
    let mut known = HashSet::new();
    let mut statement = connection.prepare(
        "INSERT INTO record (kind, workspace, project, key, data, time, run)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (kind, workspace, key, coalesce(project, '')) WHERE key IS NOT NULL
         DO UPDATE SET data = excluded.data, time = excluded.time, run = excluded.run",
    )?;
    for record in records {
        let workspace = &record.owner.workspace;
        if !known.contains(workspace) {
            let is_there = connection
                .query_row(
                    "SELECT 1 FROM workspace WHERE id = ?1",
                    [workspace.as_str()],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !is_there {
                return Err(Error::NoWorkspace(workspace.clone()));
            }
            known.insert(workspace);
        }
        statement.execute(params![
            record.kind,
            workspace.as_str(),
            record.owner.project.as_ref().map(ProjectId::as_str),
            record.key,
            record.data.to_string(),
            now,
            record.run,
        ])?;
    }
    Ok(())
}
