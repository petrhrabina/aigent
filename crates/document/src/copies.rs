//! The copy of an open document that the language servers see and that is saved, and what holds the copies.

use std::ops::Range;
use std::path::{Path, PathBuf};

use futures::channel::mpsc::UnboundedReceiver;
use git::LineChange;
use language::{Grammar, Language};
use lsp::{CopyEnded, LanguageServers};

use crate::{CopyError, Error};

/// Opens files and holds the copies of their texts, and knows how languages are coloured. The calls can take
/// long, so they are made in the background.
pub trait Copies: Send + Sync {
    /// What happens to the open documents, from now on.
    fn news(&self) -> UnboundedReceiver<News>;

    /// Opens a file for the window and for the language servers. `path` is from the folder `cwd`, or the
    /// whole one of a file outside of it.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] and [`Error::Unreadable`], [`Error::NotFile`], [`Error::NotText`] and
    /// [`Error::TooBig`] for what is no text to be edited, [`Error::Failed`] when it could not be opened.
    fn open(&self, cwd: &Path, path: &str) -> Result<OpenedDocument, Error>;

    /// Goes on with a document whose copy has ended, with its text of now. The file is not read and need
    /// not be there.
    ///
    /// # Errors
    ///
    /// [`Error::NoFolder`] and [`Error::Failed`] when what holds the copies does not start.
    fn reopen(
        &self,
        cwd: &Path,
        path: &str,
        text: DocumentText,
        origin: &DocumentOrigin,
    ) -> Result<Box<dyn DocumentCopy>, Error>;

    /// The text of the copy of an open document, once it has taken all that came before this call.
    ///
    /// # Errors
    ///
    /// [`Error::NotOpen`] when nobody has it open.
    fn text(&self, cwd: &Path, path: &str) -> Result<DocumentText, Error>;

    /// The grammar for the colours of a language, after those that are used inside of its files. It can be
    /// downloaded for it. None when there is none for now and it is no news.
    ///
    /// # Errors
    ///
    /// [`Error::NoColours`] when it cannot be downloaded or used, once for each try.
    fn grammars(&self, language: &'static Language) -> Result<Vec<Grammar>, Error>;
}

/// What happens to an open document without its window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// The copy could not follow the changes and needs the whole text.
    OutOfStep(FileId),
    /// Another program has written, removed or brought back the file. What is there says
    /// [`DocumentCopy::read_disk`]: an answer in the order of the saves cannot be older than one of them, as
    /// these news could.
    FileChanged(FileId),
}

/// Which file it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FileId {
    /// The folder that is worked over, whose language servers see the file.
    pub cwd: PathBuf,
    /// The path from there, or the whole one of a file outside of it.
    pub path: String,
}

/// A file that was opened, see [`Copies::open`].
pub struct OpenedDocument {
    /// As it is on the disk, with its own line breaks.
    pub text: String,
    /// The number of this text. Each change has a number greater by one.
    pub revision: u64,
    /// What a save may write over.
    pub origin: DocumentOrigin,
    /// Whether the file cannot be written.
    pub is_read_only: bool,
    /// The way to the copy of the text.
    pub copy: Box<dyn DocumentCopy>,
}

/// What is on the disk under the name of an open document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnDisk {
    /// A text, which can be another one than the document has.
    Text {
        /// The whole text.
        text: String,
        /// What a save of a text that comes from this may write over.
        origin: DocumentOrigin,
        /// Whether the file cannot be written.
        is_read_only: bool,
    },
    /// Something that the window cannot show, `reason` says why.
    Unreadable {
        /// In a sentence without its subject and full stop.
        reason: String,
        /// What a save may write over.
        origin: DocumentOrigin,
    },
    /// The file is gone.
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
        /// In words for the user.
        message: String,
        /// What the disk has now.
        left: DocumentOrigin,
    },
}

/// What was on the disk when the text was read from it. Only who holds the copies understands it, the document
/// gives it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentOrigin(String);

impl DocumentOrigin {
    /// In the words of who holds the copies.
    #[must_use]
    pub fn new(origin: String) -> Self {
        Self(origin)
    }

    /// The same words.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The way to the copy of one open document. Dropping it closes the document.
///
/// The calls never wait, so unlike those of [`Copies`] they are made on the thread of the
/// window, right as the changes come. That is what keeps the order: a pool of threads would not.
pub trait DocumentCopy: Send {
    /// The edits of one change, each in the text after the one before it. `revision` is greater by
    /// one than the last one. When the copy cannot follow, it says [`News::OutOfStep`] and waits for
    /// [`Self::replace`].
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

/// `text` in place of the bytes `range`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentEdit {
    /// What goes away, in bytes.
    pub range: Range<usize>,
    /// What comes there.
    pub text: String,
    /// The length in bytes of the whole text before the edit, by which a wrong copy is found.
    pub length_before: usize,
}

/// The text of the copy and its number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentText {
    /// The whole text.
    pub text: String,
    /// Its number.
    pub revision: u64,
}
