//! An open file as the window edits it. The backend has a copy of its text, which the language
//! servers see.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use crate::{BackendError, LanguageServers, Severity};
use git::LineChange;

/// A file that was opened, see [`crate::Backend::open_document`].
pub struct OpenedDocument {
    /// As it is on the disk, with its own line breaks.
    pub text: String,
    /// The number of this text. Each change has a number greater by one.
    pub revision: u64,
    pub origin: DocumentOrigin,
    /// Whether the file cannot be written.
    pub is_read_only: bool,
    pub copy: Box<dyn DocumentCopy>,
}

/// What is on the disk under the name of an open document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnDisk {
    Text {
        text: String,
        origin: DocumentOrigin,
        is_read_only: bool,
    },
    /// Something that the window cannot show, `reason` says why.
    Unreadable {
        reason: String,
        origin: DocumentOrigin,
    },
    NoFile,
}

/// How a save ended that got as far as the disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Saved {
    /// The disk has the text, which comes from this now.
    Written(DocumentOrigin),
    /// Nothing was written: another program has written the file since the text was read from it.
    Refused,
    /// The write failed after it had begun, and this is what it has left. `message` says why, and
    /// where a copy of the file from before is.
    Broken {
        message: String,
        left: DocumentOrigin,
    },
}

/// What was on the disk when the text was read from it. Only the backend understands it, the window
/// gives it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentOrigin(String);

impl DocumentOrigin {
    #[must_use]
    pub fn new(origin: String) -> Self {
        Self(origin)
    }

    #[must_use]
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
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy has ended, the change is lost then.
    fn change(
        &self,
        edits: Vec<DocumentEdit>,
        revision: u64,
    ) -> Result<(), CopyEnded>;

    /// The whole text, in place of what the copy has.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy has ended.
    fn replace(&self, text: String, revision: u64) -> Result<(), CopyEnded>;

    /// The text comes from another state of the disk than the copy was made from. A save writes over
    /// that one and over no other.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy has ended.
    fn comes_from(&self, origin: &DocumentOrigin) -> Result<(), CopyEnded>;

    /// The text is that of the disk, which another program has written. Servers that check the files
    /// on the disk do it then.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy has ended.
    fn took_disk_text(&self) -> Result<(), CopyEnded>;

    /// Writes the text with this number to the file. It asks at once, so that the save stands in the
    /// order of the changes, and the answer is waited for elsewhere.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy has ended. How the save itself went is in the answer.
    fn save(&self, revision: u64) -> Result<Answer<Saved>, CopyEnded>;

    /// Reads the file again, in the order of the changes and the saves too.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy has ended. How the read itself went is in the answer.
    fn read_disk(&self) -> Result<Answer<OnDisk>, CopyEnded>;

    /// The lines that the last commit does not have so, in the text as it is when this is called.
    /// `None` when git does not know of the file.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy has ended.
    fn changes(&self) -> Result<Answer<Option<Vec<LineChange>>>, CopyEnded>;

    /// The language servers that see the copy.
    fn servers(&self) -> &dyn LanguageServers;
}

/// Waits for the answer, so it is called in the background.
pub type Answer<T> = Box<dyn FnOnce() -> Result<T, CopyError> + Send>;

/// Why a copy gave no answer.
#[derive(Clone, Debug, PartialEq)]
pub enum CopyError {
    /// Whether it still did what was asked is not known.
    Ended,
    /// The copy has another text than the one with that number, so it needs
    /// [`DocumentCopy::replace`].
    OutOfStep,
    Failed(BackendError),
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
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
    /// As the server has sent it. It gets it back when it is asked what to do with it.
    pub item: Value,
}
