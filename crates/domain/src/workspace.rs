//! A workspace, projects, worktrees, documentation and files.

use crate::{BackendError, ProfileId, ProjectId, Result, WorkspaceId};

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

/// A profile of Claude Code: an account, settings and threads of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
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
