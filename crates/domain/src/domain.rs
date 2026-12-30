//! The model of the application and the interface through which it reads and changes all data. It
//! does not depend on GPUI.
//!
//! A workspace is a codebase. A project is a long-lived context of work in it and does not end. A
//! worktree is a place where the project is worked on, it comes and goes.

mod backend;
mod error;

pub use backend::Backend;
pub use error::{BackendError, ErrorKind, Result};

pub use ::project::{Project, ProjectId};
pub use ::workspace::{Workspace, WorkspaceId};
pub use ::worktree::{Worktree, WorktreeId};
