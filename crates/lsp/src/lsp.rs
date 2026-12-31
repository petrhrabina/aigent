//! What the language servers know of the code: what is wrong in it, what they are at, and their answers
//! about an open document.
//!
//! [`Servers`] is what the window sees of them in the folder that its tools work over, [`Symbols`] what the
//! palette looks for and [`Places`] the list of where a name is used. The questions about one document are
//! [`LanguageServers`], and who has the document asks them. What runs the servers is a [`Host`], which is
//! [`LocalHost`] in the application.

#![deny(missing_docs)]

mod abilities;
mod answers;
mod asked;
mod client;
mod diagnostic;
mod dispatch;
mod document_change;
mod error;
mod filter;
mod folder;
mod given;
#[expect(
    missing_docs,
    reason = "it is the protocol of Lapce, whose names are those of the messages"
)]
pub mod host;
mod known;
mod local;
mod markdown;
mod place;
mod places;
mod plugins;
#[expect(
    missing_docs,
    reason = "it is the protocol of Lapce, whose names are those of the messages"
)]
pub mod psp;
mod questions;
mod requests;
mod running;
mod servers;
mod serving;
mod symbols;
mod told;

use std::path::{Path, PathBuf};

use futures::channel::mpsc::UnboundedReceiver;

pub use answers::{
    Abilities, ActionSteps, CodeAction, Coloured, Completion, Completions,
    Definition, EditOfFile, FilesEdit, Highlight, Hint, Hover, Indent, Parameter,
    ParameterLabel, Relation, RenameTarget, ServerItem, Signature, Signatures,
    Symbol, TextChange,
};
pub use asked::LocalQuestions;
pub use client::wait_for_servers;
pub use diagnostic::{CodeDiagnostic, FileDiagnostics, Severity};
pub use document_change::DocumentChange;
pub use error::{CopyEnded, Error};
pub use folder::ServersOfFolder;
pub use known::{CodeProblem, CodeProblems, FileProblems};
pub use local::LocalHost;
pub use place::{Utf16Position, in_line};
pub use places::{Found, Places};
pub use plugins::{PluginSource, Plugins};
pub use questions::{Asked, LanguageServers};
pub use requests::{
    ServersNotification, ServersRpc, client_capabilities, workspace_uri,
};
pub use running::Running;
pub use servers::{Event, Servers};
pub use serving::LocalServes;
pub use symbols::{Source, Symbols, SymbolsOf};

/// Runs the language servers of each folder. They start with the first open document that they are for. The
/// calls do not wait for the servers.
pub trait Host: Send + Sync {
    /// What the servers say by themselves from now on.
    fn news(&self) -> UnboundedReceiver<News>;

    /// Ends the servers of the folder and starts those that its open documents need, also one that has
    /// failed. A folder where none runs is no error.
    fn restart(&self, cwd: &Path);

    /// The end of the edit that [`News::EditAsked`] has asked for, and why it was not done. A server that
    /// has ended meanwhile is no error.
    fn answer_edit(&self, cwd: &Path, id: u64, failure: Option<String>);
}

/// What the language servers of the folder `cwd` say without being asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// One has looked at a file, open or not. This carries the data, as they are of one text of the file,
    /// which can have another one by the time somebody asked.
    Diagnostics(FileDiagnostics),
    /// One has started or ended, so [`LanguageServers::abilities`] of the documents can be others.
    Changed {
        /// The folder.
        cwd: PathBuf,
    },
    /// One knows more than before, so the hints and the colours are to be asked for again.
    KnowMore {
        /// The folder.
        cwd: PathBuf,
    },
    /// How far one is with a longer work, such as reading the project. It can come hundreds of times in a
    /// second.
    Work {
        /// The folder.
        cwd: PathBuf,
        /// Which work of which server it is.
        id: (u64, String),
        /// `None` once it is done.
        work: Option<ServerWork>,
    },
    /// One has ended by itself or could not start. It does not start again before [`Host::restart`].
    Failed {
        /// The folder.
        cwd: PathBuf,
        /// Of the plugin that starts it.
        name: String,
        /// In a sentence without its full stop.
        why: String,
    },
    /// One wants files to be edited, as a part of the command that it carries out. It waits for
    /// [`Host::answer_edit`] with this number.
    EditAsked {
        /// The folder.
        cwd: PathBuf,
        /// The number for the answer.
        id: u64,
        /// What it wants.
        edit: FilesEdit,
    },
}

/// A longer work of a language server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerWork {
    /// What it does, such as `Indexing`.
    pub title: String,
    /// What it is at, such as `12/48 (serde)`.
    pub message: Option<String>,
    /// How much of it is done, when the server knows.
    pub percent: Option<u32>,
}
