//! A workspace, projects, worktrees, documentation and files.

use crate::{BackendError, ProfileId, Result};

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
