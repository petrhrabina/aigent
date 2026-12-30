//! The files of the folder that the tools of the window work over, one folder of them at a time.
//!
//! [`Explorer`] says which folder it is and when its files are others, a tree reads them by itself. What it
//! needs of the disk is [`Files`], which is [`LocalFiles`] in the application. The text of an open file is
//! elsewhere, in the crate `document`.

#![deny(missing_docs)]

mod error;
mod local;
mod state;
mod watch;

use std::path::{Path, PathBuf};

use futures::channel::mpsc::UnboundedReceiver;
use loadable::Listing;

pub use error::Error;
pub use local::LocalFiles;
pub use state::{Changed, Explorer};

/// A file or a folder in a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The path from the folder that is worked over, such as `src/main.rs`.
    pub path: String,
    /// The last part of the path.
    pub name: String,
    /// Whether it can have entries of its own.
    pub is_folder: bool,
}

/// Reads folders. The calls wait for the disk, so they belong to a background thread, but for
/// [`Self::changed`] and [`Self::watch`].
pub trait Files: Send + Sync {
    /// The folders where files came or went from now on, of those that are watched, see [`Self::watch`].
    fn changed(&self) -> UnboundedReceiver<PathBuf>;

    /// Watches this folder in place of the one before. When the watch begins, the folder is told as changed:
    /// what was read of it before can be old. Does not wait for the disk.
    fn watch(&self, cwd: Option<&Path>);

    /// What is right in `folder`, a path from `cwd`. An empty one is `cwd` itself. Folders are first. What
    /// `left_out` matches is not there: patterns as in `.gitignore`.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] and [`Error::Unreadable`]. An entry whose name is no text is only a problem of the
    /// listing.
    fn entries(
        &self,
        cwd: &Path,
        folder: &str,
        left_out: &[String],
    ) -> Result<Listing<Entry, Error>, Error>;

    /// The lines of a file with these numbers, from one and without their ends. One past the end is empty,
    /// and so are all of a file that is too large to be searched.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] and [`Error::Unreadable`].
    fn lines(
        &self,
        cwd: &Path,
        path: &str,
        numbers: &[usize],
    ) -> Result<Vec<String>, Error>;
}
