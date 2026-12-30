//! The table with the folders of worktrees, also of those that are gone: the threads that ran there are
//! found by them.

use std::path::{Path, PathBuf};

use project::ProjectId;
use rusqlite::{Connection, params};

/// The folder of a worktree and what git does not know of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    /// The folder.
    pub cwd: PathBuf,
    /// The main folder of its workspace.
    pub main: PathBuf,
    /// The project that it is in, if it is in one.
    pub project: Option<ProjectId>,
}

/// Those of the workspace over `main`.
pub(crate) fn list(
    connection: &Connection,
    main: &Path,
) -> rusqlite::Result<Vec<Folder>> {
    connection
        .prepare(
            "SELECT cwd, main, project FROM worktree
             WHERE main = ?1 ORDER BY cwd",
        )?
        .query_map([main.to_string_lossy()], |row| {
            Ok(Folder {
                cwd: PathBuf::from(row.get::<_, String>(0)?),
                main: PathBuf::from(row.get::<_, String>(1)?),
                project: row.get::<_, Option<String>>(2)?.map(ProjectId::new),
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
        "INSERT INTO worktree (cwd, main, project) VALUES (?1, ?2, ?3)
         ON CONFLICT (cwd) DO UPDATE SET
             main = excluded.main, project = excluded.project",
        params![
            folder.cwd.to_string_lossy(),
            folder.main.to_string_lossy(),
            folder.project.as_ref().map(ProjectId::as_str),
        ],
    )
}

/// Remembers the folder of a worktree in no project. One that is known stays as it is.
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
    fn the_folder_keeps_its_project() {
        let mut connection = Connection::open_in_memory().unwrap();
        db::make_tables(&mut connection).unwrap();
        let sql =
            "INSERT INTO project (id, cwd, name) VALUES ('p', '/code/app', 'P')";
        connection.execute(sql, []).unwrap();
        let main = Path::new("/code/app");
        let mut folder = Folder {
            cwd: "/code/app-invoices".into(),
            main: main.into(),
            project: None,
        };
        set(&connection, &folder).unwrap();
        assert_eq!(list(&connection, main).unwrap(), [folder.clone()]);
        folder.project = Some(ProjectId::new("p"));
        set(&connection, &folder).unwrap();
        assert_eq!(list(&connection, main).unwrap(), [folder.clone()]);
        assert_eq!(list(&connection, Path::new("/code")).unwrap(), []);
        // Another workspace over the same repository does not take it away.
        keep(&connection, &folder.cwd, Path::new("/code")).unwrap();
        assert_eq!(list(&connection, main).unwrap(), [folder.clone()]);
        for _ in 0..2 {
            forget(&connection, &folder.cwd).unwrap();
            assert_eq!(list(&connection, main).unwrap(), []);
        }
    }
}
