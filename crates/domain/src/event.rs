//! What the backend says by itself, without being asked.

use std::path::PathBuf;

use crate::{FileDiagnostics, FilesEdit};

/// Mostly it says only what changed. Who shows the thing asks for it again, so what nobody shows is
/// not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendEvent {
    /// A language server has looked at a file, open or not. This carries the data, as they are of one
    /// text of the file, which can have another one by the time somebody asked.
    Diagnostics(FileDiagnostics),
    /// The copy of an open document could not follow its changes and needs the whole text.
    DocumentOutOfStep { cwd: PathBuf, path: String },
    /// A language server of `cwd` has started or ended, so [`crate::LanguageServers::abilities`] of
    /// its documents can be others.
    ServersChanged { cwd: PathBuf },
    /// A language server knows more than before, so the hints and the colours are to be asked for
    /// again.
    ServersKnowMore { cwd: PathBuf },
    /// How far a language server of `cwd` is with a longer work, such as reading the project. It can
    /// come hundreds of times in a second.
    ServerWork {
        cwd: PathBuf,
        /// Which work of which server it is.
        id: (u64, String),
        /// `None` once it is done.
        work: Option<ServerWork>,
    },
    /// A language server of `cwd` has ended by itself or could not start. It does not start again
    /// before [`crate::Backend::restart_servers`].
    ServerFailed {
        cwd: PathBuf,
        /// Of the plugin that starts it.
        name: String,
        /// In a sentence without its full stop.
        why: String,
    },
    /// A language server wants files to be edited, as a part of the command that it carries out. It
    /// waits for [`crate::Backend::answer_edit`] with this number.
    EditAsked {
        cwd: PathBuf,
        id: u64,
        edit: FilesEdit,
    },
    /// Another program has written, removed or brought back the file of an open document. What is
    /// there says [`crate::DocumentCopy::read_disk`]: an answer in the order of the saves cannot be
    /// older than one of them, as an event could.
    DocumentFileChanged { cwd: PathBuf, path: String },
}

/// A longer work of a language server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerWork {
    pub title: String,
    /// What it is at, such as `12/48 (serde)`.
    pub message: Option<String>,
    pub percent: Option<u32>,
}

/// The side of the backend, which says them.
pub type EventSender = events::Sender<BackendEvent>;
