//! What git says of a folder: its state, the changed files, their diffs and the commit.
//!
//! [`Changes`] is the state of one folder, that over which the tools of the window work. [`Diff`] is one
//! diff that somebody looks at. Both ask [`Repositories`], which is [`LocalRepositories`] in the
//! application: libgit2 reads the repository and the program `git` changes it.
//!
//! For other parts that work with a repository there is [`WorkspaceRepository`], which finds it, [`run`],
//! which starts git, and [`Watch`], which says when git can say something else.

#![deny(missing_docs)]

mod changes;
mod diff;
mod error;
mod folder;
mod local;
mod patch;
mod read;
mod repositories;
mod repository;
mod status;
#[cfg(any(test, feature = "test-support"))]
pub mod support;
#[cfg(test)]
mod tests;
mod watch;
mod write;

pub use changes::{Changes, Event};
pub use diff::Diff;
pub use error::Error;
pub use local::LocalRepositories;
pub use repositories::{Changed, HOOKS, Repositories};
pub use repository::WorkspaceRepository;
pub use status::{
    Change, ChangeKind, LeftOut, LineChange, LineCounts, Operation, Patch,
    PatchFile, Staged, Status,
};
pub use watch::{Scope, Watch};
pub use write::{keep_in_trash, run};
