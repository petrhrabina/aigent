//! What arises in the application, in one SQLite database: what Claude Code does not
//! know about its conversations.
//!
//! All calls wait for their result, so they do not belong on the thread of the UI.

mod database;
mod fault;
mod threads;
mod views;

pub use database::Store;
pub use threads::ThreadMeta;
