//! What arises in the application, in one SQLite database: for now the workspaces, the state of
//! the window, and what Claude Code does not know about its conversations.
//!
//! All calls wait for their result, so they do not belong on the thread of the UI. Whoever draws a
//! page over the data does not wait for whoever changes them.

mod database;
mod fault;
mod migrations;
mod threads;
mod ui_state;
mod workspaces;

pub use database::Store;
pub use threads::ThreadMeta;
pub use workspaces::WorkspaceRow;
