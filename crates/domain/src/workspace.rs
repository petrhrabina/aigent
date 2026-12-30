//! A workspace, projects, worktrees, documentation and files.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::{BackendError, ProfileId, ProjectId, Result, WorkspaceId, WorktreeId};

/// A name from the user without the spaces around it, an empty one is refused. `what` is whose name
/// it is, such as `A project`.
///
/// # Errors
///
/// [`crate::ErrorKind::Refused`] when nothing is left of the name.
pub fn checked_name<'a>(name: &'a str, what: &str) -> Result<&'a str> {
    let name = name.trim();
    if name.is_empty() {
        return Err(BackendError::refused(format!("{what} needs a name")));
    }
    Ok(name)
}

/// The name of the workspace over `folder`, until the user gives it another.
#[must_use]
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
    /// `None` for one that nobody has put in a project, as it was made in a terminal or by Claude.
    pub project: Option<ProjectId>,
    pub name: String,
    /// The id of the commit when it is on no branch.
    pub branch: String,
    pub cwd: PathBuf,
    /// The folder is no longer on the disk, only its threads are left.
    pub missing: bool,
    /// git was told to keep it, and why, which can be empty. It cannot be removed until it is unlocked.
    pub locked: Option<String>,
}

/// What goes away with a worktree. The user sees it before they agree to its removal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorktreeLoss {
    /// `None` when it is on no branch.
    pub branch: Option<String>,
    /// The files that differ from the last commit, and those that git does not know.
    pub files: Vec<LostFile>,
    /// What git ignores, from the folder. The path of a folder ends in `/`.
    pub ignored: Vec<String>,
    /// The commits that nothing but its branch leads to, the last one first. They are lost only with the
    /// branch, and without a branch with the worktree.
    pub commits: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LostFile {
    /// The path from the folder.
    pub path: String,
    /// `None` for one that was deleted.
    pub modified: Option<SystemTime>,
}

/// Whose documentation it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PageScope {
    Workspace(WorkspaceId),
    Project(ProjectId),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// The path from the root of the documentation, such as `guides/testing.mdx`.
    pub id: String,
    pub title: String,
    /// The name of an icon of Lucide, if the template says one. It need not exist.
    pub icon: Option<String>,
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
