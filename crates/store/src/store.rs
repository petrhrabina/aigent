//! What arises in the application, in one SQLite database: what Claude Code does not
//! know about its conversations, and the workflows with their runs.
//!
//! All calls wait for their result, so they do not belong on the thread of the UI.

mod database;
mod fault;
mod threads;
mod views;
mod workflows;

pub use database::Store;
pub use threads::ThreadMeta;
pub use workflows::{RunRow, StepRow, WorkflowRow};
