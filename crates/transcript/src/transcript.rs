//! What was said and done in a conversation of Claude Code, as the items that the window shows one below
//! another.
//!
//! [`Reader`] makes them of the messages, the same way of a live conversation and of a stored one. A
//! [`FileEdit`] is what a tool has changed in a file, and [`patch`] makes a diff of it.

#![deny(missing_docs)]

mod edits;
mod error;
mod item;
mod items;
mod reader;
mod tool;
mod turn;
mod words;

pub use edits::{patch, proposed_patch};
pub use error::Error;
pub use item::{
    EditTexts, FileEdit, Item, ItemContent, ItemId, Outcome, Subagent, ToolState,
    ToolUse, TurnEnd,
};
pub use reader::Reader;
pub use tool::proposed_text;
