//! What arises in the application, in one SQLite database: the workspaces and their projects, the state of the window,
//! what Claude Code does not know about its conversations, the workflows with their runs, and the
//! records that pages show. A page
//! reads them by SQL from views, [`Queries`] says what is allowed to it.
//!
//! All calls wait for their result, so they do not belong on the thread of the UI. Whoever draws a
//! page over the data does not wait for whoever changes them.

mod database;
mod fault;
mod migrations;
mod projects;
mod queries;
mod records;
mod schema;
mod schemas;
mod threads;
mod ui_state;
mod views;
mod workflows;
mod workspaces;

pub use database::Store;
pub use projects::{ProjectRow, WorktreeRow};
pub use queries::{Cell, Queries, QueryError, Rows};
pub use records::{Owner, Record, Which};
pub use schema::Kind;
pub use threads::ThreadMeta;
pub use views::ViewsChanged;
pub use workflows::{RunRow, StepRow, WorkflowRow};
pub use workspaces::WorkspaceRow;
