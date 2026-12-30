//! The model of the application and the interface through which it reads and changes all data. It
//! does not depend on GPUI.
//!
//! A workspace is a codebase. A project is a long-lived context of work in it and does not end. A
//! worktree is a place where the project is worked on, it comes and goes.

mod backend;
mod code;
mod document;
mod error;
mod event;
mod server;

pub use backend::{Backend, Feature};
pub use code::Severity;
pub use document::{
    Answer, CodeDiagnostic, CopyEnded, CopyError, DocumentCopy, DocumentEdit,
    DocumentOrigin, DocumentText, FileDiagnostics, OnDisk, OpenedDocument, Saved,
    Utf16Position,
};
pub use error::{BackendError, ErrorKind, Result};
pub use event::{BackendEvent, EventSender, ServerWork};
pub use server::{
    Abilities, ActionSteps, Asked, CodeAction, Coloured, Completion, Completions,
    Definition, EditOfFile, FilesEdit, Highlight, Hint, Hover, Indent,
    LanguageServers, Parameter, ParameterLabel, Relation, RenameTarget, ServerItem,
    Signature, Signatures, Symbol, TextChange,
};

pub use ::project::{Project, ProjectId};
pub use ::workspace::{Workspace, WorkspaceId};
pub use ::worktree::{Worktree, WorktreeId};
