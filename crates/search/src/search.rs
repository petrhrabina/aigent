//! Search in one folder: in the contents of its files, and in their names.
//!
//! [`Contents`] is the search for a text, [`Names`] finds files by the letters of their paths. Both work
//! over the folder of the tools of the window and ask [`Searcher`], which is [`LocalSearcher`] in the
//! application.

#![deny(missing_docs)]

mod contents;
mod error;
mod local;
mod matches;
mod names;
mod searcher;
mod text;
mod walk;

use std::sync::Arc;

use gpui_kit::{App, AppContext, Entity};

pub use contents::{Contents, State};
pub use error::Error;
pub use local::LocalSearcher;
pub use matches::{FileMatches, LineMatch};
pub use names::{Incomplete, Names};
pub use searcher::{End, Found, Id, Query, Searcher};

/// Both ways to search, over the same files.
#[derive(Clone)]
pub struct Search {
    /// In the contents of files.
    pub contents: Entity<Contents>,
    /// In their names.
    pub names: Entity<Names>,
}

impl Search {
    /// Over no folder yet.
    pub fn new(searcher: Arc<dyn Searcher>, cx: &mut App) -> Self {
        Self {
            contents: cx.new(|cx| Contents::new(searcher.clone(), cx)),
            names: cx.new(|_| Names::new(searcher)),
        }
    }
}
