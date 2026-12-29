//! An open file as the window edits it. The backend has a copy of its text, which the language
//! servers see.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use crate::Severity;

/// A file that was opened, see [`crate::Backend::open_document`].
pub struct OpenedDocument {
    /// As it is on the disk, with its own line breaks.
    pub text: String,
    /// The number of this text. Each change has a number greater by one.
    pub revision: u64,
    pub origin: DocumentOrigin,
    pub copy: Box<dyn DocumentCopy>,
}

/// What was on the disk when the text was read from it. Only the backend understands it, the window
/// gives it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentOrigin(String);

impl DocumentOrigin {
    pub fn new(origin: String) -> Self {
        Self(origin)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The way to the copy of one open document. Dropping it closes the document.
///
/// The calls never wait, so unlike those of [`crate::Backend`] they are made on the thread of the
/// window, right as the changes come. That is what keeps the order: a pool of threads would not.
pub trait DocumentCopy: Send {
    /// The edits of one change, each in the text after the one before it. `revision` is greater by
    /// one than the last one. When the copy cannot follow, the backend says
    /// [`crate::BackendEvent::DocumentOutOfStep`] and waits for [`Self::replace`].
    fn change(
        &self,
        edits: Vec<DocumentEdit>,
        revision: u64,
    ) -> Result<(), CopyEnded>;

    /// The whole text, in place of what the copy has.
    fn replace(&self, text: String, revision: u64) -> Result<(), CopyEnded>;

    /// The text comes from another state of the disk than the copy was made from.
    fn comes_from(&self, origin: &DocumentOrigin) -> Result<(), CopyEnded>;
}

/// The copy is gone with the part of the backend that had it. The document has to be opened again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyEnded;

/// `text` in place of the bytes `range`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentEdit {
    pub range: Range<usize>,
    pub text: String,
    /// The length in bytes of the whole text before the edit, by which a wrong copy is found.
    pub length_before: usize,
}

/// The text of the copy and its number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentText {
    pub text: String,
    pub revision: u64,
}

/// A place in a text as language servers count it: from zero, and in units of UTF-16.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Utf16Position {
    pub line: u32,
    pub column: u32,
}

/// All that one server knows about a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDiagnostics {
    pub cwd: PathBuf,
    /// The path from `cwd`, or the whole one of a file outside of it.
    pub path: String,
    /// Tells the servers apart. A new list takes the place of the last one of the same server.
    pub server: u64,
    /// The number of the text that the places are in, if the server says it.
    pub revision: Option<u64>,
    pub items: Arc<[CodeDiagnostic]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeDiagnostic {
    pub range: Range<Utf16Position>,
    pub severity: Severity,
    pub code: Option<String>,
    pub source: Option<String>,
    pub message: String,
}
