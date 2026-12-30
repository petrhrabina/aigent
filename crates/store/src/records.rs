//! The records: what programs and agents found out, each of a kind that has a schema.

use std::{
    collections::HashSet,
    time::{SystemTime, UNIX_EPOCH},
};

use domain::{BackendError, ProjectId, Result, RunId, WorkspaceId};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::{database::Store, fault::Attempt, views::ViewsChanged};

/// Whose the records are, and for whom a page is drawn.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Owner {
    pub workspace: WorkspaceId,
    /// `None` is the workspace itself, not all its projects.
    pub project: Option<ProjectId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub kind: String,
    pub owner: Owner,
    /// A record of the same kind, owner and key is replaced. Without a key it is always a new one.
    pub key: Option<String>,
    /// They have to fit the schema of the kind.
    pub data: Value,
    /// The run of a workflow that writes it.
    pub run: Option<RunId>,
}

/// Which records of a kind and an owner.
#[derive(Clone, Copy, Debug)]
pub enum Which<'a> {
    All,
    Key(&'a str),
}

impl Store {
    /// Writes all of `records` in one step, or none of them when one cannot be written.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when a kind has no schema or an owner is gone,
    /// [`domain::ErrorKind::Refused`] when a record does not fit its schema or two have one key.
    pub fn write_records(&self, records: Vec<Record>) -> Result<()> {
        let mut keys = HashSet::new();
        for (index, record) in records.iter().enumerate() {
            let Record {
                kind, owner, key, ..
            } = record;
            let schema = self.schemas().get(kind).ok_or_else(|| {
                BackendError::not_found(format!("The schema {kind}.json"))
            })?;
            let refused = |reason: String| {
                let key = key.as_ref().map(|key| format!(" ({key})"));
                BackendError::refused(format!(
                    "Nothing was written, record {}{} of {kind} {reason}",
                    index + 1,
                    key.unwrap_or_default(),
                ))
            };
            if let Some(problem) = schema.problem(&record.data) {
                return Err(refused(format!("does not fit its schema: {problem}")));
            }
            // The second would replace the first and nobody would know.
            if key.is_some() && !keys.insert((kind, owner, key)) {
                return Err(refused("has the key of an earlier one".to_string()));
            }
        }

        let mut changes: Vec<ViewsChanged> = Vec::new();
        for record in &records {
            let workspace = Some(record.owner.workspace.clone());
            let change = changes.iter_mut().find(|it| it.workspace == workspace);
            match change {
                Some(change) => {
                    if !change.views.contains(&record.kind) {
                        change.views.insert(record.kind.clone());
                    }
                }
                None => changes.push(ViewsChanged {
                    views: [record.kind.clone()].into(),
                    workspace,
                }),
            }
        }
        self.write("The records could not be written", move |transaction| {
            insert(transaction, &records)
        })?;
        for change in changes {
            self.tell(&change);
        }
        Ok(())
    }

    /// Removes records and says how many there were. A kind without a schema has them too.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be written.
    pub fn remove_records(
        &self,
        kind: &str,
        owner: &Owner,
        which: Which,
    ) -> Result<usize> {
        let (of, project) = (kind.to_string(), owner.project.clone());
        let workspace = owner.workspace.clone();
        let key = match which {
            Which::All => None,
            Which::Key(key) => Some(key.to_string()),
        };
        let count = self.write("The records could not be removed", move |it| {
            let project = project.as_ref().map(ProjectId::as_str);
            let count = it.execute(
                "DELETE FROM record
                 WHERE kind = ?1 AND workspace = ?2 AND project IS ?3
                     AND (?4 IS NULL OR key = ?4)",
                params![of, workspace.as_str(), project, key],
            )?;
            Ok(count)
        })?;
        if count > 0 {
            self.tell(&ViewsChanged {
                views: [kind.to_string()].into(),
                workspace: Some(owner.workspace.clone()),
            });
        }
        Ok(count)
    }
}

fn insert(connection: &Connection, records: &[Record]) -> Attempt<()> {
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
                let what = format!("The workspace {workspace}");
                return Err(BackendError::not_found(what).into());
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
            record.run.as_ref().map(RunId::as_str),
        ])?;
    }
    Ok(())
}
