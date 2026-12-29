//! A workspace, projects, worktrees, documentation and files.

use std::path::{Path, PathBuf};

use crate::{BackendError, ProfileId, ProjectId, Result, WorkspaceId, WorktreeId};

/// A name from the user without the spaces around it, an empty one is refused. `what` is whose name
/// it is, such as `A project`.
pub fn checked_name<'a>(name: &'a str, what: &str) -> Result<&'a str> {
    let name = name.trim();
    if name.is_empty() {
        return Err(BackendError::refused(format!("{what} needs a name")));
    }
    Ok(name)
}

/// The name of the workspace over `folder`, until the user gives it another.
pub fn folder_name(folder: &Path) -> String {
    // The root of the disk has no name.
    let name = folder.file_name().unwrap_or(folder.as_os_str());
    name.to_string_lossy().into_owned()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub name: String,
    /// A short path, which is unique, unlike the name.
    pub label: String,
    /// The main folder.
    pub cwd: PathBuf,
    /// The folder is no longer on the disk, or its disk is not connected.
    pub missing: bool,
}

/// A profile of Claude Code: an account, settings and threads of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub id: ProjectId,
    pub workspace: WorkspaceId,
    pub name: String,
    pub description: String,
    pub archived: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Worktree {
    pub id: WorktreeId,
    pub project: ProjectId,
    pub name: String,
    pub branch: String,
    pub cwd: PathBuf,
    /// The folder is no longer on the disk, only its threads are left.
    pub missing: bool,
}

/// Whose documentation it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PageScope {
    Workspace(WorkspaceId),
    Project(ProjectId),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// The path from the root of the documentation, such as `guides/testing`.
    pub id: String,
    pub title: String,
    pub is_folder: bool,
}

/// A document that an agent working on the project gets.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextPage {
    pub scope: PageScope,
    pub page: Page,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileEntry {
    /// The path from `cwd`, such as `src/main.rs`.
    pub path: String,
    pub name: String,
    pub is_folder: bool,
}
