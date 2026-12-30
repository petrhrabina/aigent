//! The table with the projects.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, ErrorCode, OptionalExtension, Row, params};

use crate::{Error, Project, ProjectId};

fn project(row: &Row) -> rusqlite::Result<Project> {
    Ok(Project {
        id: ProjectId::new(row.get::<_, String>(0)?),
        main: PathBuf::from(row.get::<_, String>(1)?),
        name: row.get(2)?,
        description: row.get(3)?,
        archived: row.get(4)?,
    })
}

pub(crate) fn list(
    connection: &Connection,
    main: &Path,
) -> rusqlite::Result<Vec<Project>> {
    connection
        .prepare(
            "SELECT id, cwd, name, description, archived FROM project
             WHERE cwd = ?1 ORDER BY rowid",
        )?
        .query_map([main.to_string_lossy()], project)?
        .collect()
}

pub(crate) fn find(
    connection: &Connection,
    id: &ProjectId,
) -> rusqlite::Result<Option<Project>> {
    connection
        .query_row(
            "SELECT id, cwd, name, description, archived FROM project WHERE id = ?1",
            [id.as_str()],
            project,
        )
        .optional()
}

pub(crate) fn add(
    connection: &Connection,
    main: &Path,
    name: &str,
    description: &str,
) -> Result<Project, Error> {
    connection
        .query_row(
            "INSERT INTO project (cwd, name, description) VALUES (?1, ?2, ?3)
             RETURNING id, cwd, name, description, archived",
            params![main.to_string_lossy(), name, description],
            project,
        )
        .map_err(|error| taken(error, name))
}

pub(crate) fn rename(
    connection: &Connection,
    id: &ProjectId,
    name: &str,
) -> Result<(), Error> {
    let sql = "UPDATE project SET name = ?2 WHERE id = ?1";
    let count = connection.execute(sql, [id.as_str(), name]);
    known(count.map_err(|error| taken(error, name))?, id)
}

pub(crate) fn describe(
    connection: &Connection,
    id: &ProjectId,
    description: &str,
) -> Result<(), Error> {
    let sql = "UPDATE project SET description = ?2 WHERE id = ?1";
    known(connection.execute(sql, [id.as_str(), description])?, id)
}

pub(crate) fn set_archived(
    connection: &Connection,
    id: &ProjectId,
    is_archived: bool,
) -> Result<(), Error> {
    let sql = "UPDATE project SET archived = ?2 WHERE id = ?1";
    known(
        connection.execute(sql, params![id.as_str(), is_archived])?,
        id,
    )
}

/// `count` is that of the rows that were changed.
fn known(count: usize, id: &ProjectId) -> Result<(), Error> {
    if count == 0 {
        return Err(Error::Unknown(id.clone()));
    }
    Ok(())
}

/// The only rule of the table that a name can break is that of the index over the names.
fn taken(error: rusqlite::Error, name: &str) -> Error {
    match error.sqlite_error_code() {
        Some(ErrorCode::ConstraintViolation) => Error::Taken(name.to_string()),
        _ => error.into(),
    }
}
