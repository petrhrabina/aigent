//! The table with the folders of worktrees, also of those that are gone: the threads that ran there are
//! found by them.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};

/// The folder of a worktree.
#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    /// The folder.
    pub cwd: PathBuf,
    /// The main folder of its workspace.
    pub main: PathBuf,
}

/// Those of the workspace over `main`.
pub(crate) fn list(
    connection: &Connection,
    main: &Path,
) -> rusqlite::Result<Vec<Folder>> {
    connection
        .prepare(
            "SELECT cwd, main FROM worktree
             WHERE main = ?1 ORDER BY cwd",
        )?
        .query_map([main.to_string_lossy()], |row| {
            Ok(Folder {
                cwd: PathBuf::from(row.get::<_, String>(0)?),
                main: PathBuf::from(row.get::<_, String>(1)?),
            })
        })?
        .collect()
}

/// Keeps the folder in place of what was known of it.
pub(crate) fn set(
    connection: &Connection,
    folder: &Folder,
) -> rusqlite::Result<usize> {
    connection.execute(
        "INSERT INTO worktree (cwd, main) VALUES (?1, ?2)
         ON CONFLICT (cwd) DO UPDATE SET main = excluded.main",
        params![folder.cwd.to_string_lossy(), folder.main.to_string_lossy(),],
    )
}

/// Remembers the folder of a worktree. One that is known stays as it is.
pub(crate) fn keep(
    connection: &Connection,
    cwd: &Path,
    main: &Path,
) -> rusqlite::Result<usize> {
    connection.execute(
        "INSERT INTO worktree (cwd, main) VALUES (?1, ?2)
         ON CONFLICT (cwd) DO NOTHING",
        [cwd, main].map(|it| it.to_string_lossy()),
    )
}

/// One that is not known is no error.
pub(crate) fn forget(
    connection: &Connection,
    cwd: &Path,
) -> rusqlite::Result<usize> {
    connection.execute(
        "DELETE FROM worktree WHERE cwd = ?1",
        [cwd.to_string_lossy()],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_remembered_until_it_is_forgotten() {
        let mut connection = Connection::open_in_memory().unwrap();
        db::make_tables(&mut connection).unwrap();
        let main = Path::new("/code/app");
        let folder = Folder {
            cwd: "/code/app-invoices".into(),
            main: main.into(),
        };
        set(&connection, &folder).unwrap();
        assert_eq!(
            list(&connection, main).unwrap(),
            std::slice::from_ref(&folder)
        );
        // What an older version has written next to it stays.
        let sql =
            "INSERT INTO project (id, cwd, name) VALUES ('p', '/code/app', 'P');
                   UPDATE worktree SET project = 'p'";
        connection.execute_batch(sql).unwrap();
        set(&connection, &folder).unwrap();
        let project = "SELECT project FROM worktree";
        let project = connection.query_row(project, [], |it| it.get(0));
        assert_eq!(project, Ok("p".to_string()));
        assert_eq!(list(&connection, Path::new("/code")).unwrap(), []);
        // Another workspace over the same repository does not take it away.
        keep(&connection, &folder.cwd, Path::new("/code")).unwrap();
        assert_eq!(
            list(&connection, main).unwrap(),
            std::slice::from_ref(&folder)
        );
        for _ in 0..2 {
            forget(&connection, &folder.cwd).unwrap();
            assert_eq!(list(&connection, main).unwrap(), []);
        }
    }
}
