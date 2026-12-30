//! The workspaces and their order.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use domain::{BackendError, Result, WorkspaceId};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{
    database::Store,
    fault::{Attempt, Fault},
    views::{PROJECTS, RUNS, THREADS, ViewsChanged, WORKSPACES},
};

#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceRow {
    pub id: WorkspaceId,
    pub name: String,
    pub cwd: PathBuf,
}

impl Store {
    /// All workspaces in their order.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be read.
    pub fn workspaces(&self) -> Result<Vec<WorkspaceRow>> {
        self.read("The workspaces could not be read", list)
    }

    /// Adds a workspace to the end. Two paths to one folder, such as by a link, are two folders
    /// here: the caller finds the real one.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::Refused`] when the folder is a workspace already, or its path is not a
    /// full one in UTF-8.
    pub fn add_workspace(&self, name: &str, cwd: &Path) -> Result<WorkspaceRow> {
        let (name, cwd) = (name.to_string(), cwd.to_path_buf());
        let what_failed = "The workspace could not be added";
        let (row, mut views) = self.write(what_failed, move |transaction| {
            let row = add(transaction, name, &cwd)?;
            let views = take_records_back(transaction, &row)?;
            Ok((row, views))
        })?;
        // Its projects can wait for it since an earlier one.
        views.extend([WORKSPACES.to_string(), PROJECTS.to_string()]);
        self.tell(&ViewsChanged::everywhere(views));
        Ok(row)
    }

    /// Gives the workspace another name.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such workspace.
    pub fn rename_workspace(&self, id: &WorkspaceId, name: &str) -> Result<()> {
        let (id, name) = (id.clone(), name.to_string());
        self.write("The workspace could not be renamed", move |transaction| {
            rename(transaction, &id, &name)
        })?;
        self.tell(&ViewsChanged::everywhere([WORKSPACES.to_string()]));
        Ok(())
    }

    /// Forgets the workspace. Its folder stays as it is, and its records, projects, workflows and runs
    /// wait for a new workspace over the folder.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such workspace.
    pub fn remove_workspace(&self, id: &WorkspaceId) -> Result<()> {
        let id = id.clone();
        let what_failed = "The workspace could not be removed";
        let mut views = self.write(what_failed, move |transaction| {
            let views = leave_records(transaction, &id)?;
            remove(transaction, &id)?;
            Ok(views)
        })?;
        views.extend([WORKSPACES, THREADS, PROJECTS].map(str::to_string));
        self.tell(&ViewsChanged::everywhere(views));
        Ok(())
    }

    /// Moves the workspace so that it is at the index `to` of the list. The others keep their order.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such workspace.
    pub fn move_workspace(&self, id: &WorkspaceId, to: usize) -> Result<()> {
        let id = id.clone();
        self.write("The workspace could not be moved", move |transaction| {
            move_to(transaction, &id, to)
        })?;
        self.tell(&ViewsChanged::everywhere([WORKSPACES.to_string()]));
        Ok(())
    }
}

fn list(connection: &Connection) -> rusqlite::Result<Vec<WorkspaceRow>> {
    connection
        .prepare("SELECT id, name, cwd FROM workspace ORDER BY position")?
        .query_map([], |row| {
            Ok(WorkspaceRow {
                id: WorkspaceId::new(row.get::<_, String>(0)?),
                name: row.get(1)?,
                cwd: PathBuf::from(row.get::<_, String>(2)?),
            })
        })?
        .collect()
}

fn add(connection: &Connection, name: String, cwd: &Path) -> Attempt<WorkspaceRow> {
    let folder = cwd.display();
    if !cwd.is_absolute() {
        return Err(BackendError::refused(format!(
            "The folder {folder} is not a full path"
        ))
        .into());
    }
    // `/code/`, `/code/.` and `/code` are one folder.
    let cwd: PathBuf = cwd.components().collect();
    let Some(text) = cwd.to_str() else {
        return Err(BackendError::refused(format!(
            "The name of the folder {folder} is not in UTF-8"
        ))
        .into());
    };
    let id: Option<String> = connection
        .query_row(
            "INSERT INTO workspace (name, cwd, position)
             VALUES (?1, ?2, (SELECT count(*) FROM workspace))
             ON CONFLICT (cwd) DO NOTHING
             RETURNING id",
            [&name, text],
            |row| row.get(0),
        )
        .optional()?;
    let Some(id) = id else {
        return Err(BackendError::refused(format!(
            "The folder {folder} is a workspace already"
        ))
        .into());
    };
    Ok(WorkspaceRow {
        id: WorkspaceId::new(id),
        name,
        cwd,
    })
}

/// Besides the records, what waits for a new workspace over the same folder.
const WAIT_TOO: [&str; 2] = ["workflow", "run"];

/// Writes the folder to the records, the workflows and the runs of a workspace that is going away, and
/// says which views had them.
fn leave_records(
    connection: &Connection,
    id: &WorkspaceId,
) -> Attempt<BTreeSet<String>> {
    let mut views: BTreeSet<String> = connection
        .prepare(
            "UPDATE record SET cwd = (SELECT cwd FROM workspace WHERE id = ?1)
             WHERE workspace = ?1 RETURNING kind",
        )?
        .query_map([id.as_str()], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for table in WAIT_TOO {
        let count = connection.execute(
            &format!(
                "UPDATE {table} SET cwd = (SELECT cwd FROM workspace WHERE id = ?1)
                 WHERE workspace = ?1"
            ),
            [id.as_str()],
        )?;
        if table == "run" && count > 0 {
            views.insert(RUNS.to_string());
        }
    }
    Ok(views)
}

/// Gives a new workspace what an earlier one over the same folder had, and says which views have it.
fn take_records_back(
    connection: &Connection,
    row: &WorkspaceRow,
) -> Attempt<BTreeSet<String>> {
    let mut views: BTreeSet<String> = connection
        .prepare(
            "UPDATE record SET workspace = ?1, cwd = NULL
             WHERE workspace IS NULL AND cwd = ?2 RETURNING kind",
        )?
        .query_map([row.id.as_str(), &row.cwd.to_string_lossy()], |row| {
            row.get(0)
        })?
        .collect::<rusqlite::Result<_>>()?;
    for table in WAIT_TOO {
        let count = connection.execute(
            &format!(
                "UPDATE {table} SET workspace = ?1, cwd = NULL
                 WHERE workspace IS NULL AND cwd = ?2"
            ),
            [row.id.as_str(), &row.cwd.to_string_lossy()],
        )?;
        if table == "run" && count > 0 {
            views.insert(RUNS.to_string());
        }
    }
    Ok(views)
}

fn rename(connection: &Connection, id: &WorkspaceId, name: &str) -> Attempt<()> {
    let changed = connection.execute(
        "UPDATE workspace SET name = ?2 WHERE id = ?1",
        [id.as_str(), name],
    )?;
    if changed == 0 {
        return Err(unknown(id));
    }
    Ok(())
}

fn remove(connection: &Connection, id: &WorkspaceId) -> Attempt<()> {
    let position = position_of(connection, id)?;
    connection.execute("DELETE FROM workspace WHERE id = ?1", [id.as_str()])?;
    connection.execute(
        "UPDATE workspace SET position = position - 1 WHERE position > ?1",
        [position],
    )?;
    Ok(())
}

fn move_to(connection: &Connection, id: &WorkspaceId, to: usize) -> Attempt<()> {
    let from = position_of(connection, id)?;
    let count: usize =
        connection
            .query_row("SELECT count(*) FROM workspace", [], |row| row.get(0))?;
    if to >= count {
        return Err(BackendError::refused(format!(
            "The workspace cannot be at the index {to}, there are {count}"
        ))
        .into());
    }
    // Those between the two places step aside.
    connection.execute(
        "UPDATE workspace
         SET position = CASE
             WHEN position = ?1 THEN ?2
             WHEN ?1 < ?2 THEN position - 1
             ELSE position + 1
         END
         WHERE position BETWEEN min(?1, ?2) AND max(?1, ?2)",
        params![from, to],
    )?;
    Ok(())
}

fn position_of(connection: &Connection, id: &WorkspaceId) -> Attempt<usize> {
    connection
        .query_row(
            "SELECT position FROM workspace WHERE id = ?1",
            [id.as_str()],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| unknown(id))
}

fn unknown(id: &WorkspaceId) -> Fault {
    BackendError::not_found(format!("The workspace {id}")).into()
}

/// What holds after any changes: the list is what they make of it, numbered from 0 without gaps.
#[cfg(test)]
mod properties {
    use proptest::{prelude::*, sample::Index};

    use super::*;
    use crate::migrations::{STEPS, migrate};

    #[derive(Clone, Debug)]
    enum Change {
        Add,
        Remove(Index),
        Move(Index, Index),
    }

    fn change() -> impl Strategy<Value = Change> {
        prop_oneof![
            2 => Just(Change::Add),
            1 => any::<Index>().prop_map(Change::Remove),
            2 => any::<(Index, Index)>().prop_map(|(of, to)| Change::Move(of, to)),
        ]
    }

    fn done<T>(attempt: Attempt<T>) -> T {
        attempt.unwrap_or_else(|fault| panic!("{:?}", fault.told("SQLite")))
    }

    proptest! {
        #[test]
        fn the_order_has_no_gaps_and_no_duplicates(
            changes in prop::collection::vec(change(), 0..20)
        ) {
            let mut connection = Connection::open_in_memory().unwrap();
            done(migrate(&mut connection, STEPS));
            let mut expected: Vec<WorkspaceRow> = Vec::new();
            for (number, change) in changes.into_iter().enumerate() {
                match change {
                    Change::Add => {
                        let cwd = PathBuf::from(format!("/code/{number}"));
                        let name = number.to_string();
                        expected.push(done(add(&connection, name, &cwd)));
                    }
                    _ if expected.is_empty() => {}
                    Change::Remove(of) => {
                        let gone = expected.remove(of.index(expected.len()));
                        done(remove(&connection, &gone.id));
                    }
                    Change::Move(of, to) => {
                        let moved = expected.remove(of.index(expected.len()));
                        let to = to.index(expected.len() + 1);
                        done(move_to(&connection, &moved.id, to));
                        expected.insert(to, moved);
                    }
                }
                prop_assert_eq!(&list(&connection).unwrap(), &expected);
                let positions: Vec<usize> = connection
                    .prepare("SELECT position FROM workspace ORDER BY position")
                    .unwrap()
                    .query_map([], |row| row.get(0))
                    .unwrap()
                    .collect::<rusqlite::Result<_>>()
                    .unwrap();
                prop_assert_eq!(positions, (0..expected.len()).collect::<Vec<_>>());
            }
        }
    }
}
