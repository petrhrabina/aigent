//! What git says of a folder: its state, the changed files, their diffs and the commit.
//!
//! [`Changes`] is the state of one folder, that over which the tools of the window work. [`Diff`] is one
//! diff that somebody looks at. Both ask [`Repositories`], which is [`LocalRepositories`] in the
//! application.

#![deny(missing_docs)]

mod changes;
mod diff;
mod error;
mod local;
mod repositories;
mod status;

pub use changes::{Changes, Event};
pub use diff::Diff;
pub use error::Error;
pub use local::LocalRepositories;
pub use repositories::{Changed, HOOKS, Repositories};
pub use status::{
    Change, ChangeKind, LeftOut, LineChange, LineCounts, Operation, Patch,
    PatchFile, Staged, Status,
};
