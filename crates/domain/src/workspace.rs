//! A workspace, projects, worktrees, documentation and files.

use std::path::PathBuf;

use crate::{ProfileId, ProjectId, WorkspaceId, WorktreeId};

#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub name: String,
    /// A short path, which is unique, unlike the name.
    pub label: String,
    /// The main folder.
    pub cwd: PathBuf,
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
