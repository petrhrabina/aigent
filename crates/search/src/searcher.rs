//! What the search needs of the files.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::channel::mpsc::UnboundedReceiver;
use loadable::Listing;

use crate::{Error, FileMatches};

/// What is searched for in the contents of files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    /// The text, or the expression.
    pub text: String,
    /// `a` is not `A`.
    pub is_case_sensitive: bool,
    /// Not a part of a longer word.
    pub is_whole_word: bool,
    /// The text is a regular expression.
    pub is_regex: bool,
}

/// The number of one search. A later search has a greater one, in the whole application.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Id(u64);

impl Id {
    /// Another one than all before.
    #[must_use]
    pub fn next() -> Self {
        static LAST: AtomicU64 = AtomicU64::new(0);
        Self(LAST.fetch_add(1, Ordering::Relaxed) + 1)
    }

    pub(crate) fn number(self) -> u64 {
        self.0
    }
}

impl From<u64> for Id {
    fn from(number: u64) -> Self {
        Self(number)
    }
}

/// Why a search has ended by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// All files were searched.
    All,
    /// There are more matches than a search tells of.
    Limit,
    /// The regular expression is wrong, and why.
    BadPattern(String),
}

/// What a search has found since the last time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Which search it is.
    pub search: Id,
    /// The files with their lines.
    pub files: Vec<FileMatches>,
    /// It comes once, with the last files. A search that was stopped says nothing more.
    pub end: Option<End>,
}

/// Searches in the files of folders. What git ignores is left out, and what `left_out` matches: patterns
/// as in `.gitignore`. The calls wait for the disk, so they belong to a background thread, but for
/// [`Self::stop`].
pub trait Searcher: Send + Sync {
    /// What the searches find from now on.
    fn found(&self) -> UnboundedReceiver<Found>;

    /// The paths of all files under `cwd` from there, in the order of their names.
    ///
    /// # Errors
    ///
    /// [`Error::NoFolder`] and [`Error::Unreadable`]. A file whose name is no text is only a problem of
    /// the listing.
    fn paths(
        &self,
        cwd: &Path,
        left_out: &[String],
    ) -> Result<Listing<String, Error>, Error>;

    /// Starts a search in the contents of these files, for an open one in its text of now. What it finds
    /// comes as [`Found`] with the number `search`. It ends the search in this folder that was started
    /// before it.
    ///
    /// # Errors
    ///
    /// Those of [`Self::paths`]. That the pattern is wrong comes as [`End::BadPattern`].
    fn start(
        &self,
        cwd: &Path,
        query: &Query,
        left_out: &[String],
        search: Id,
    ) -> Result<(), Error>;

    /// Ends the search, also one whose start is still on its way. It does not wait.
    fn stop(&self, cwd: &Path, search: Id);
}
