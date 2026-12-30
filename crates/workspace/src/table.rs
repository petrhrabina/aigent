//! The table with the workspaces and their order.
//!
//! What is of a workspace in the tables of other parts waits for it when it goes away, and is of the next
//! one over the same folder. The triggers of the tables see to it.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};

use crate::{Error, WorkspaceId};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub id: WorkspaceId,
    pub name: String,
    pub cwd: PathBuf,
}

pub(crate) fn list(connection: &Connection) -> rusqlite::Result<Vec<Row>> {
    connection
        .prepare("SELECT id, name, cwd FROM workspace ORDER BY position")?
        .query_map([], |row| {
            Ok(Row {
                id: WorkspaceId::new(row.get::<_, String>(0)?),
                name: row.get(1)?,
                cwd: PathBuf::from(row.get::<_, String>(2)?),
            })
        })?
        .collect()
}

pub(crate) fn add(
    connection: &Connection,
    name: String,
    cwd: &Path,
) -> Result<Row, Error> {
    // `/code/`, `/code/.` and `/code` are one folder.
    let folder: PathBuf = cwd.components().collect();
    let text = folder.to_str().filter(|_| cwd.is_absolute());
    let text = text.ok_or_else(|| Error::Path(cwd.to_path_buf()))?;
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
    let id = id.ok_or_else(|| Error::Known(folder.clone()))?;
    Ok(Row {
        id: WorkspaceId::new(id),
        name,
        cwd: folder,
    })
}

pub(crate) fn rename(
    connection: &Connection,
    id: &WorkspaceId,
    name: &str,
) -> Result<(), Error> {
    let changed = connection.execute(
        "UPDATE workspace SET name = ?2 WHERE id = ?1",
        [id.as_str(), name],
    )?;
    if changed == 0 {
        return Err(Error::Unknown(id.clone()));
    }
    Ok(())
}

pub(crate) fn remove(
    connection: &Connection,
    id: &WorkspaceId,
) -> Result<Row, Error> {
    let mut rows = list(connection)?;
    let position = position_of(&rows, id)?;
    connection.execute("DELETE FROM workspace WHERE id = ?1", [id.as_str()])?;
    connection.execute(
        "UPDATE workspace SET position = position - 1 WHERE position > ?1",
        [position],
    )?;
    Ok(rows.remove(position))
}

pub(crate) fn move_to(
    connection: &Connection,
    id: &WorkspaceId,
    to: usize,
) -> Result<(), Error> {
    let rows = list(connection)?;
    let from = position_of(&rows, id)?;
    let count = rows.len();
    if to >= count {
        return Err(Error::Outside { to, count });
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

/// The positions are the numbers from 0 without gaps, so it is the index too.
fn position_of(rows: &[Row], id: &WorkspaceId) -> Result<usize, Error> {
    let found = rows.iter().position(|row| row.id == *id);
    found.ok_or_else(|| Error::Unknown(id.clone()))
}

/// What holds after any changes: the list is what they make of it, numbered from 0 without gaps.
#[cfg(test)]
mod properties {
    use proptest::prelude::*;
    use proptest::sample::Index;

    use super::*;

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

    proptest! {
        #[test]
        fn the_order_has_no_gaps_and_no_duplicates(
            changes in prop::collection::vec(change(), 0..20)
        ) {
            let mut connection = Connection::open_in_memory().unwrap();
            db::make_tables(&mut connection).unwrap();
            let mut expected: Vec<Row> = Vec::new();
            for (number, change) in changes.into_iter().enumerate() {
                match change {
                    Change::Add => {
                        let cwd = PathBuf::from(format!("/code/{number}"));
                        let name = number.to_string();
                        expected.push(add(&connection, name, &cwd).unwrap());
                    }
                    _ if expected.is_empty() => {}
                    Change::Remove(of) => {
                        let gone = expected.remove(of.index(expected.len()));
                        let removed = remove(&connection, &gone.id).unwrap();
                        prop_assert_eq!(removed, gone);
                    }
                    Change::Move(of, to) => {
                        let moved = expected.remove(of.index(expected.len()));
                        let to = to.index(expected.len() + 1);
                        move_to(&connection, &moved.id, to).unwrap();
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
