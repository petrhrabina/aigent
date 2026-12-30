//! The projects of the workspaces, and which worktrees belong to them. What there is of worktrees knows
//! git, here is only what it does not.
//!
//! Both are kept by the main folder of the workspace and not by its id: a workspace that was removed
//! and added again finds them.

use std::path::{Path, PathBuf};

use domain::{BackendError, ProjectId, Result};
use rusqlite::{Connection, ErrorCode, OptionalExtension, Row};

use crate::database::Store;
use crate::fault::{Attempt, Fault};
use crate::views::{PROJECTS, ViewsChanged};

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectRow {
    pub id: ProjectId,
    /// The main folder of its workspace.
    pub main: PathBuf,
    pub name: String,
    pub description: String,
    pub archived: bool,
}

/// The folder of a worktree, also of one that is gone: the threads that ran there are found by it.
#[derive(Clone, Debug, PartialEq)]
pub struct WorktreeRow {
    pub cwd: PathBuf,
    /// The main folder of its workspace.
    pub main: PathBuf,
    pub project: Option<ProjectId>,
}

impl Store {
    /// The projects of the workspace over the folder `main`, the archived ones too, the oldest first.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be read.
    pub fn projects(&self, main: &Path) -> Result<Vec<ProjectRow>> {
        self.read("The projects could not be read", |it| {
            it.prepare(
                "SELECT id, cwd, name, description, archived FROM project
                 WHERE cwd = ?1 ORDER BY rowid",
            )?
            .query_map([main.to_string_lossy()], project)?
            .collect()
        })
    }

    /// One project by its id, also an archived one.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such project.
    pub fn project(&self, id: &ProjectId) -> Result<ProjectRow> {
        let found = self.read("The project could not be read", |it| {
            it.query_row(
                "SELECT id, cwd, name, description, archived FROM project
                 WHERE id = ?1",
                [id.as_str()],
                project,
            )
            .optional()
        })?;
        found.ok_or_else(|| BackendError::not_found(format!("The project {id}")))
    }

    /// Two projects of one workspace cannot have the same name.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::Refused`] when the workspace has a project of this name.
    pub fn add_project(
        &self,
        main: &Path,
        name: &str,
        description: &str,
    ) -> Result<ProjectRow> {
        let what_failed = "The project could not be created";
        let main_text = main.to_string_lossy().into_owned();
        let (name, description) = (name.to_string(), description.to_string());
        let row = self.write(what_failed, move |it| {
            it.query_row(
                "INSERT INTO project (cwd, name, description) VALUES (?1, ?2, ?3)
                 RETURNING id, cwd, name, description, archived",
                [&main_text, &name, &description],
                project,
            )
            .map_err(|error| name_taken(error, &name))
        })?;
        self.tell(&ViewsChanged::everywhere([PROJECTS.to_string()]));
        Ok(row)
    }

    /// Gives the project another name.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::Refused`] when the workspace has a project of this name,
    /// [`domain::ErrorKind::NotFound`] when there is no such project.
    pub fn rename_project(&self, id: &ProjectId, name: &str) -> Result<()> {
        let name = name.to_string();
        self.change_project(id, "The project could not be renamed", move |it, id| {
            it.execute("UPDATE project SET name = ?2 WHERE id = ?1", [id, &name])
                .map_err(|error| name_taken(error, &name))
        })
    }

    /// Gives the project another description.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such project.
    pub fn describe_project(&self, id: &ProjectId, description: &str) -> Result<()> {
        let text = description.to_string();
        let what_failed = "The description could not be saved";
        self.change_project(id, what_failed, move |it, id| {
            let sql = "UPDATE project SET description = ?2 WHERE id = ?1";
            Ok(it.execute(sql, [id, &text])?)
        })
    }

    /// Puts the project away, or takes it back.
    ///
    /// # Errors
    ///
    /// [`domain::ErrorKind::NotFound`] when there is no such project.
    pub fn set_project_archived(
        &self,
        id: &ProjectId,
        is_archived: bool,
    ) -> Result<()> {
        let what_failed = "The archive could not be changed";
        self.change_project(id, what_failed, move |it, id| {
            let sql = "UPDATE project SET archived = ?2 WHERE id = ?1";
            Ok(it.execute(sql, (id, is_archived))?)
        })
    }

    /// `change` says how many rows it has changed.
    fn change_project(
        &self,
        id: &ProjectId,
        what_failed: &str,
        change: impl FnOnce(&Connection, &str) -> Attempt<usize> + Send + 'static,
    ) -> Result<()> {
        let id = id.to_string();
        self.write(what_failed, move |it| match change(it, &id)? {
            0 => {
                let what = format!("The project {id}");
                Err(BackendError::not_found(what).into())
            }
            _ => Ok(()),
        })?;
        self.tell(&ViewsChanged::everywhere([PROJECTS.to_string()]));
        Ok(())
    }

    /// The folders of the worktrees of the workspace over `main`, also of those that are gone.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be read.
    pub fn worktree_folders(&self, main: &Path) -> Result<Vec<WorktreeRow>> {
        self.read("The folders of worktrees could not be read", |it| {
            it.prepare(
                "SELECT cwd, main, project FROM worktree
                 WHERE main = ?1 ORDER BY cwd",
            )?
            .query_map([main.to_string_lossy()], |row| {
                Ok(WorktreeRow {
                    cwd: PathBuf::from(row.get::<_, String>(0)?),
                    main: PathBuf::from(row.get::<_, String>(1)?),
                    project: row.get::<_, Option<String>>(2)?.map(ProjectId::new),
                })
            })?
            .collect()
        })
    }

    /// Keeps the folder of a worktree, in place of what was known of it.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be written, or when there is no such project.
    pub fn set_worktree_folder(&self, row: &WorktreeRow) -> Result<()> {
        let row = row.clone();
        self.write("The worktree could not be saved", move |it| {
            it.execute(
                "INSERT INTO worktree (cwd, main, project) VALUES (?1, ?2, ?3)
                 ON CONFLICT (cwd) DO UPDATE SET
                     main = excluded.main, project = excluded.project",
                (
                    row.cwd.to_string_lossy(),
                    row.main.to_string_lossy(),
                    row.project.as_ref().map(ProjectId::as_str),
                ),
            )?;
            Ok(())
        })
    }

    /// Remembers the folder of a worktree that nobody has put in a project. One that is known stays as it
    /// is.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be written.
    pub fn keep_worktree_folder(&self, cwd: &Path, main: &Path) -> Result<()> {
        let folders = [cwd, main].map(|it| it.to_string_lossy().into_owned());
        self.write("The worktree could not be saved", move |it| {
            it.execute(
                "INSERT INTO worktree (cwd, main) VALUES (?1, ?2)
                 ON CONFLICT (cwd) DO NOTHING",
                folders,
            )?;
            Ok(())
        })
    }

    /// One that is not known is no error.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be written.
    pub fn forget_worktree_folder(&self, cwd: &Path) -> Result<()> {
        let cwd = cwd.to_string_lossy().into_owned();
        self.write("The worktree could not be forgotten", move |it| {
            it.execute("DELETE FROM worktree WHERE cwd = ?1", [cwd])?;
            Ok(())
        })
    }
}

fn project(row: &Row) -> rusqlite::Result<ProjectRow> {
    Ok(ProjectRow {
        id: ProjectId::new(row.get::<_, String>(0)?),
        main: PathBuf::from(row.get::<_, String>(1)?),
        name: row.get(2)?,
        description: row.get(3)?,
        archived: row.get(4)?,
    })
}

/// The only rule of the table that a name can break is that of the index over the names.
fn name_taken(error: rusqlite::Error, name: &str) -> Fault {
    match error.sqlite_error_code() {
        Some(ErrorCode::ConstraintViolation) => {
            BackendError::refused(format!("The project “{name}” already exists"))
                .into()
        }
        _ => error.into(),
    }
}
