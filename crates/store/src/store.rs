//! What arises in the application, in one SQLite database: for now the workspaces and the state of
//! the window.
//!
//! All calls wait for their result, so they do not belong on the thread of the UI. Whoever draws a
//! page over the data does not wait for whoever changes them.

mod database;
mod fault;
mod migrations;
mod ui_state;
mod workspaces;

pub use database::Store;
pub use workspaces::WorkspaceRow;
