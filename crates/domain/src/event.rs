//! What the backend says by itself, without being asked.

use std::path::PathBuf;

/// Mostly it says only what changed. Who shows the thing asks for it again, so what nobody shows is
/// not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendEvent {
    /// The copy of an open document could not follow its changes and needs the whole text.
    DocumentOutOfStep { cwd: PathBuf, path: String },
    /// Another program has written, removed or brought back the file of an open document. What is
    /// there says [`crate::DocumentCopy::read_disk`]: an answer in the order of the saves cannot be
    /// older than one of them, as an event could.
    DocumentFileChanged { cwd: PathBuf, path: String },
}

/// The side of the backend, which says them.
pub type EventSender = events::Sender<BackendEvent>;
