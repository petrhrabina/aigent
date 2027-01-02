//! The table with the workspaces and their order.
//!
//! What is of a workspace in the tables of other parts waits for it when it goes away, and is of the next
//! one over the same folder. The triggers of the tables see to it.

use std::env;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};

use crate::{Error, Workspace, WorkspaceId, folder_name, gathered, shifted};

/// All of them with what only the disk knows.
pub(crate) fn list(connection: &Connection) -> rusqlite::Result<Vec<Workspace>> {
    let home = env::home_dir();
    connection
        .prepare(
            "SELECT own.id, own.name, own.cwd, own.main, repository.id
             FROM workspace AS own
             LEFT JOIN workspace AS repository
                 ON repository.cwd = own.main AND repository.id <> own.id
             ORDER BY own.position",
        )?
        .query_map([], |row| {
            let cwd = PathBuf::from(row.get::<_, String>(2)?);
            Ok(Workspace {
                id: WorkspaceId::new(row.get::<_, String>(0)?),
                name: row.get(1)?,
                label: short_path(&cwd, home.as_deref()),
                main: PathBuf::from(row.get::<_, String>(3)?),
                repository: row.get::<_, Option<String>>(4)?.map(WorkspaceId::new),
                missing: !cwd.is_dir(),
                cwd,
            })
        })?
        .collect()
}

/// Adds the folder to the end, or a worktree of `main` after its repository.
pub(crate) fn add(
    connection: &Connection,
    name: &str,
    cwd: &Path,
    main: Option<&Path>,
) -> Result<Workspace, Error> {
    let cwd = plain(cwd)?;
    let main = main.map(plain).transpose()?;
    if let Some(main) = &main {
        // One that is there stays as it is.
        insert(connection, &folder_name(main), main, main)?;
    }
    let of = main.as_ref().unwrap_or(&cwd);
    let id = insert(connection, name, &cwd, of)?;
    let id = id.ok_or_else(|| Error::Known(cwd.clone()))?;
    put_in_order(connection)?;
    find(connection, &id)
}

/// The path as it is kept: `/code/`, `/code/.` and `/code` are one folder.
fn plain(folder: &Path) -> Result<PathBuf, Error> {
    let plain: PathBuf = folder.components().collect();
    let is_kept = folder.is_absolute() && plain.to_str().is_some();
    is_kept
        .then_some(plain)
        .ok_or_else(|| Error::Path(folder.to_path_buf()))
}

/// `None` when the folder is there already.
fn insert(
    connection: &Connection,
    name: &str,
    cwd: &Path,
    main: &Path,
) -> Result<Option<WorkspaceId>, Error> {
    let id: Option<String> = connection
        .query_row(
            "INSERT INTO workspace (name, cwd, main, position)
             VALUES (?1, ?2, ?3, (SELECT count(*) FROM workspace))
             ON CONFLICT (cwd) DO NOTHING
             RETURNING id",
            params![name, cwd.to_string_lossy(), main.to_string_lossy()],
            |row| row.get(0),
        )
        .optional()?;
    Ok(id.map(WorkspaceId::new))
}

fn find(connection: &Connection, id: &WorkspaceId) -> Result<Workspace, Error> {
    let mut all = list(connection)?.into_iter();
    let found = all.find(|it| it.id == *id);
    found.ok_or_else(|| Error::Unknown(id.clone()))
}

/// Puts each worktree after its repository and numbers all from 0 without gaps.
fn put_in_order(connection: &Connection) -> Result<(), Error> {
    let order = gathered(list(connection)?);
    number(connection, order.iter().map(|it| &it.id))
}

fn number<'a>(
    connection: &Connection,
    ids: impl Iterator<Item = &'a WorkspaceId>,
) -> Result<(), Error> {
    let mut numbered =
        connection.prepare("UPDATE workspace SET position = ?2 WHERE id = ?1")?;
    for (position, id) in ids.enumerate() {
        numbered.execute(params![id.as_str(), position])?;
    }
    Ok(())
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

/// Removes it with its worktrees, and returns them all, itself first.
pub(crate) fn remove(
    connection: &Connection,
    id: &WorkspaceId,
) -> Result<Vec<Workspace>, Error> {
    let found = find(connection, id)?;
    let others = list(connection)?.into_iter();
    let others = others.filter(|it| it.is_worktree() && it.owner() == id);
    let removed = std::iter::once(found).chain(others).collect();
    // The worktrees go with it by the rule of the table.
    connection.execute("DELETE FROM workspace WHERE id = ?1", [id.as_str()])?;
    put_in_order(connection)?;
    Ok(removed)
}

pub(crate) fn shift(
    connection: &Connection,
    id: &WorkspaceId,
    is_up: bool,
) -> Result<(), Error> {
    find(connection, id)?;
    match shifted(&list(connection)?, id, is_up) {
        Some(order) => number(connection, order.iter()),
        None => Ok(()),
    }
}

/// The path with `~` in place of the folder of the user.
fn short_path(path: &Path, home: Option<&Path>) -> String {
    let inside = home.and_then(|home| path.strip_prefix(home).ok());
    match inside {
        Some(inside) if inside.as_os_str().is_empty() => "~".to_string(),
        Some(inside) => format!("~/{}", inside.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_inside_the_folder_of_the_user_is_short() {
        let home = Path::new("/Users/me");
        for (path, short) in [
            ("/Users/me/code/app", "~/code/app"),
            ("/Users/me", "~"),
            ("/Users/meadow/app", "/Users/meadow/app"),
            ("/opt/app", "/opt/app"),
        ] {
            assert_eq!(short_path(Path::new(path), Some(home)), short);
        }
        assert_eq!(short_path(home, None), "/Users/me");
    }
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
        AddWorktree(Index),
        Remove(Index),
        Shift(Index, bool),
    }

    fn change() -> impl Strategy<Value = Change> {
        prop_oneof![
            2 => Just(Change::Add),
            2 => any::<Index>().prop_map(Change::AddWorktree),
            1 => any::<Index>().prop_map(Change::Remove),
            2 => any::<(Index, bool)>().prop_map(|(of, is_up)| Change::Shift(of, is_up)),
        ]
    }

    proptest! {
        #[test]
        fn the_order_has_no_gaps_and_repositories_stay_together(
            changes in prop::collection::vec(change(), 0..20)
        ) {
            let mut connection = Connection::open_in_memory().unwrap();
            db::make_tables(&mut connection).unwrap();
            for (number, change) in changes.into_iter().enumerate() {
                let before = list(&connection).unwrap();
                let (name, cwd) =
                    (number.to_string(), PathBuf::from(format!("/code/{number}")));
                match change {
                    Change::Add => {
                        let added = add(&connection, &name, &cwd, None).unwrap();
                        let now = list(&connection).unwrap();
                        prop_assert_eq!(now.last(), Some(&added));
                    }
                    _ if before.is_empty() => {}
                    Change::AddWorktree(of) => {
                        let main = &before[of.index(before.len())].main;
                        let added = add(&connection, &name, &cwd, Some(main)).unwrap();
                        prop_assert!(added.is_worktree() && added.main == *main);
                    }
                    Change::Remove(of) => {
                        let gone = &before[of.index(before.len())];
                        let removed = remove(&connection, &gone.id).unwrap();
                        prop_assert_eq!(&removed[0], gone);
                        prop_assert!(removed.iter().all(|it| it.owner() == gone.owner()));
                        let left = list(&connection).unwrap();
                        prop_assert_eq!(left.len() + removed.len(), before.len());
                    }
                    Change::Shift(of, is_up) => {
                        let moved = &before[of.index(before.len())].id;
                        shift(&connection, moved, is_up).unwrap();
                        let expected = shifted(&before, moved, is_up);
                        let now = list(&connection).unwrap().into_iter().map(|it| it.id);
                        let now: Vec<_> = now.collect();
                        let same: Vec<_> = before.iter().map(|it| it.id.clone()).collect();
                        prop_assert_eq!(now, expected.unwrap_or(same));
                    }
                }
                let now = list(&connection).unwrap();
                prop_assert_eq!(&gathered(now.clone()), &now);
                let positions: Vec<usize> = connection
                    .prepare("SELECT position FROM workspace ORDER BY position")
                    .unwrap()
                    .query_map([], |row| row.get(0))
                    .unwrap()
                    .collect::<rusqlite::Result<_>>()
                    .unwrap();
                prop_assert_eq!(positions, (0..now.len()).collect::<Vec<_>>());
            }
        }
    }
}
