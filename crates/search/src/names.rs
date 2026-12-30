//! Files found by the letters of their paths.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use diagnostics::{Call, note};
use gpui_kit::{AppContext, Context, EventEmitter, Task};
use loadable::{Listing, Loadable};

use crate::{Error, Searcher};

/// How many files one query finds, the best ones.
const MOST: usize = 100;

/// The list of files is not whole: files that are not in it, or why there is none.
#[derive(Clone, Debug)]
pub struct Incomplete {
    /// What is wrong.
    pub errors: Vec<Error>,
    /// There is a list all the same.
    pub is_partial: bool,
}

/// Finds files of the folder by their names. The list of all files is read once, and again only after
/// something has changed. That it has found others is a `notify`.
pub struct Names {
    searcher: Arc<dyn Searcher>,
    cwd: Option<PathBuf>,
    left_out: Vec<String>,
    /// `None` while nobody finds files.
    query: Option<String>,
    found: Loadable<Vec<String>, Error>,
    paths: Option<Arc<Vec<String>>>,
    /// Nothing has changed since the last read of the paths began.
    is_current: bool,
    reading: Option<Task<()>>,
    matching: Option<Task<()>>,
}

impl EventEmitter<Incomplete> for Names {}

impl Names {
    /// Over no folder yet, see [`Self::show`].
    #[must_use]
    pub fn new(searcher: Arc<dyn Searcher>) -> Self {
        Self {
            searcher,
            cwd: None,
            left_out: Vec::new(),
            query: None,
            found: Loadable::Ready(Vec::new()),
            paths: None,
            is_current: false,
            reading: None,
            matching: None,
        }
    }

    /// What is looked for, `None` while nobody finds files.
    #[must_use]
    pub fn query(&self) -> Option<&str> {
        self.query.as_deref()
    }

    /// The paths of the files, the best first.
    #[must_use]
    pub fn found(&self) -> &Loadable<Vec<String>, Error> {
        &self.found
    }

    /// Who searches, for a list of files of its own.
    #[must_use]
    pub fn searcher(&self) -> Arc<dyn Searcher> {
        self.searcher.clone()
    }

    /// What the user wants to see in no list of files.
    #[must_use]
    pub fn left_out(&self) -> &[String] {
        &self.left_out
    }

    /// Finds files by the letters of their path, the best first, until [`Self::stop`]. An empty query
    /// finds none, but the list of files is read for the next one.
    pub fn find(&mut self, query: String, cx: &mut Context<Self>) {
        if self.query.is_none() {
            note("find files", "");
        }
        self.query = Some(query);
        if !self.is_current {
            self.read(cx);
        }
        self.find_best(cx);
    }

    /// Nobody wants the files any more, the palette is closed. Their list stays.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.query.take().is_some() {
            self.found = Loadable::Ready(Vec::new());
            self.matching = None;
            // One that could not be read is read again with the next palette.
            self.is_current &= self.reading.is_some() || self.paths.is_some();
            cx.notify();
        }
    }

    /// The tools work over another folder now.
    pub fn show(&mut self, cwd: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.cwd != cwd {
            self.cwd = cwd;
            self.reading = None;
            self.paths = None;
            self.is_current = false;
        }
        if let Some(query) = self.query.clone() {
            self.find(query, cx);
        }
    }

    /// Files came or went in the folder.
    pub fn files_changed(&mut self, cwd: &Path, cx: &mut Context<Self>) {
        if self.cwd.as_deref() == Some(cwd) {
            self.is_current = false;
            if self.query.is_some() {
                self.read(cx);
            }
        }
    }

    /// The user wants to see other files in no list.
    pub fn set_left_out(&mut self, left_out: Vec<String>, cx: &mut Context<Self>) {
        if self.left_out != left_out {
            self.left_out = left_out;
            if let Some(cwd) = self.cwd.clone() {
                self.files_changed(&cwd, cx);
            }
        }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd.clone() else {
            return;
        };
        // One that is read ends first, or changes that come all the time would let none end.
        if self.reading.is_some() {
            return;
        }
        self.is_current = true;
        let (searcher, left_out) = (self.searcher.clone(), self.left_out.clone());
        let reading = cx.background_spawn(async move {
            Call::new("search", "file_paths", &cwd.display().to_string())
                .observe(|| searcher.paths(&cwd, &left_out))
        });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let listing = reading.await;
            let told = this.update(cx, |this, cx| this.on_read(listing, cx));
            if told.is_err() {
                tracing::trace!("files were listed after the window was closed");
            }
        }));
    }

    fn on_read(
        &mut self,
        listing: Result<Listing<String, Error>, Error>,
        cx: &mut Context<Self>,
    ) {
        self.reading = None;
        match listing {
            Ok(Listing { items, problems }) => {
                if !problems.is_empty() {
                    cx.emit(Incomplete {
                        errors: problems,
                        is_partial: true,
                    });
                }
                self.paths = Some(Arc::new(items));
                if self.query.is_some() {
                    self.find_best(cx);
                    if !self.is_current {
                        self.read(cx);
                    }
                }
            }
            Err(error) => {
                self.paths = None;
                cx.emit(Incomplete {
                    errors: vec![error.clone()],
                    is_partial: false,
                });
                self.found = Loadable::Failed(error);
                cx.notify();
            }
        }
    }

    /// Matches the files with the query in the background. What was found for the last one stays
    /// meanwhile.
    fn find_best(&mut self, cx: &mut Context<Self>) {
        let query = self.query.clone().unwrap_or_default();
        let is_empty = self.found.items().is_empty();
        let Some(paths) = self.paths.clone() else {
            if self.reading.is_some() {
                self.found = Loadable::Loading;
            }
            cx.notify();
            return;
        };
        if query.is_empty() {
            self.matching = None;
            self.found = Loadable::Ready(Vec::new());
            cx.notify();
            return;
        }
        if is_empty {
            self.found = Loadable::Loading;
        }
        let matching = cx.background_spawn(async move {
            let texts = paths.iter().map(String::as_str);
            let best = fuzzy::best(&query, texts, MOST);
            best.into_iter().map(|at| paths[at].clone()).collect()
        });
        self.matching = Some(cx.spawn(async move |this, cx| {
            let found = matching.await;
            let told = this.update(cx, |this, cx| {
                this.found = Loadable::Ready(found);
                cx.notify();
            });
            if told.is_err() {
                tracing::trace!("files were found after the window was closed");
            }
        }));
        cx.notify();
    }
}
