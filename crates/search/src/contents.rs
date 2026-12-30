//! The search in the contents of files.

use std::path::PathBuf;
use std::sync::Arc;

use diagnostics::{Call, note};
use futures::StreamExt;
use gpui_kit::{AppContext, Context, EventEmitter, Task};

use crate::{End, Error, FileMatches, Found, Id, Query, Searcher};

/// How far the search is.
#[derive(Clone, Debug, Default)]
pub enum State {
    /// There is nothing to search for.
    #[default]
    Idle,
    /// More can come.
    Running,
    /// It was stopped before its end, as nobody saw it. It starts again with the panel.
    Stopped,
    /// It is at its end.
    Done {
        /// There are more matches than those that were found.
        has_more: bool,
    },
    /// The regular expression is wrong, and why.
    BadPattern(String),
    /// The files cannot be searched.
    Failed(Error),
}

/// The search for a text and what it has found. Only one runs at a time, and only while somebody sees it:
/// the panel, see [`Self::set_seen`], or the palette until [`Self::leave`]. That there is more is a
/// `notify`, an event is only a failure.
pub struct Contents {
    searcher: Arc<dyn Searcher>,
    cwd: Option<PathBuf>,
    left_out: Vec<String>,
    query: Query,
    files: Vec<FileMatches>,
    matches: usize,
    state: State,
    is_old: bool,
    version: usize,
    /// The folder and the number of the search that runs.
    running: Option<(PathBuf, Id)>,
    /// One that has not started yet ends with this.
    starting: Option<Task<()>>,
    is_seen: bool,
}

impl EventEmitter<Error> for Contents {}

impl Contents {
    /// Over no folder yet, see [`Self::show`].
    pub fn new(searcher: Arc<dyn Searcher>, cx: &mut Context<Self>) -> Self {
        let mut found = searcher.found();
        cx.spawn(async move |this, cx| {
            while let Some(found) = found.next().await {
                let told = this.update(cx, |this, cx| this.on_found(found, cx));
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            searcher,
            cwd: None,
            left_out: Vec::new(),
            query: Query::default(),
            files: Vec::new(),
            matches: 0,
            state: State::Idle,
            is_old: false,
            version: 0,
            running: None,
            starting: None,
            is_seen: false,
        }
    }

    // What there is

    /// What is searched for.
    #[must_use]
    pub fn query(&self) -> &Query {
        &self.query
    }

    /// What was found, in the order it came.
    #[must_use]
    pub fn files(&self) -> &[FileMatches] {
        &self.files
    }

    /// How many matches there are in [`Self::files`].
    #[must_use]
    pub fn matches(&self) -> usize {
        self.matches
    }

    /// How far it is.
    #[must_use]
    pub fn state(&self) -> &State {
        &self.state
    }

    /// Whether the files are of the query before this one. They stay in sight until the first ones of
    /// this one come, or the list would blink with each letter.
    #[must_use]
    pub fn is_old(&self) -> bool {
        self.is_old
    }

    /// Grows whenever [`Self::files`] are others.
    #[must_use]
    pub fn version(&self) -> usize {
        self.version
    }

    /// For the journal of problems, without what is searched for.
    #[must_use]
    pub fn summary(&self) -> String {
        let state = match &self.state {
            State::BadPattern(_) => "bad pattern".to_string(),
            state => format!("{state:?}"),
        };
        let (matches, files) = (self.matches, self.files.len());
        format!("{state}, {matches} matches in {files} files")
    }

    // What the user does

    /// Searches for something else, which ends the search before.
    pub fn search(&mut self, query: Query, cx: &mut Context<Self>) {
        // What the user searches for is not written down.
        note(
            "search",
            format!(
                "case {}, word {}, regex {}",
                query.is_case_sensitive, query.is_whole_word, query.is_regex
            ),
        );
        self.query = query;
        self.start(cx);
    }

    /// Searches for a plain text, unless its results are here already.
    pub fn search_plain(&mut self, text: String, cx: &mut Context<Self>) {
        let is_here =
            self.query.text == text && !matches!(self.state, State::Stopped);
        if !is_here {
            let query = Query {
                text,
                ..Query::default()
            };
            self.search(query, cx);
        }
    }

    /// Searches again after a failure.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        note("retry", "search");
        self.start(cx);
    }

    /// The palette is closed. Its search goes on only for the panel.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        if !self.is_seen && self.end() {
            self.state = State::Stopped;
            cx.notify();
        }
    }

    /// Whether the panel is in sight. A search that nobody sees does not run.
    pub fn set_seen(&mut self, is_seen: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.is_seen, is_seen) == is_seen {
            return;
        }
        if is_seen && matches!(self.state, State::Stopped) {
            self.start(cx);
        } else if !is_seen && self.end() {
            self.state = State::Stopped;
            cx.notify();
        }
    }

    /// The tools work over another folder now, so all that was found is of no use.
    pub fn show(&mut self, cwd: Option<PathBuf>, cx: &mut Context<Self>) {
        self.end();
        self.cwd = cwd;
        self.forget_files();
        if !self.query.text.is_empty() {
            self.state = State::Stopped;
            if self.is_seen {
                self.start(cx);
            }
        }
        cx.notify();
    }

    /// Nothing is searched for any more, as after a switch of the workspace.
    pub fn forget(&mut self, cx: &mut Context<Self>) {
        self.end();
        self.query = Query::default();
        self.forget_files();
        self.state = State::Idle;
        cx.notify();
    }

    /// What the user wants to see in no search, from the next one on.
    pub fn set_left_out(&mut self, left_out: Vec<String>) {
        self.left_out = left_out;
    }

    // How it runs

    fn start(&mut self, cx: &mut Context<Self>) {
        self.end();
        if self.query.text.is_empty() {
            self.forget_files();
            self.state = State::Idle;
            cx.notify();
            return;
        }
        let Some(cwd) = self.cwd.clone() else { return };
        let id = Id::next();
        self.state = State::Running;
        self.is_old = true;
        self.running = Some((cwd.clone(), id));
        let (searcher, query) = (self.searcher.clone(), self.query.clone());
        let left_out = self.left_out.clone();
        let starting = cx.background_spawn(async move {
            Call::new("search", "search_text", &cwd.display().to_string())
                .observe(|| searcher.start(&cwd, &query, &left_out, id))
        });
        self.starting = Some(cx.spawn(async move |this, cx| {
            let Err(error) = starting.await else { return };
            let told = this.update(cx, |this, cx| {
                if this.is_running(id) {
                    this.running = None;
                    this.forget_files();
                    this.state = State::Failed(error.clone());
                    cx.emit(error);
                    cx.notify();
                }
            });
            if told.is_err() {
                tracing::trace!("a search has failed after the window was closed");
            }
        }));
        cx.notify();
    }

    fn is_running(&self, id: Id) -> bool {
        self.running.as_ref().is_some_and(|(_, it)| *it == id)
    }

    fn on_found(&mut self, found: Found, cx: &mut Context<Self>) {
        // What an older search had on its way.
        if !self.is_running(found.search) {
            return;
        }
        if self.is_old {
            self.forget_files();
        }
        let lines = found.files.iter().flat_map(|it| &it.lines);
        self.matches += lines.map(|it| it.ranges.len()).sum::<usize>();
        self.files.extend(found.files);
        self.version += 1;
        if let Some(end) = found.end {
            self.running = None;
            self.state = match end {
                End::All => State::Done { has_more: false },
                End::Limit => State::Done { has_more: true },
                End::BadPattern(reason) => State::BadPattern(reason),
            };
        }
        cx.notify();
    }

    /// Ends the search that runs, if there is one. What it has found stays.
    fn end(&mut self) -> bool {
        self.starting = None;
        let Some((cwd, id)) = self.running.take() else {
            return false;
        };
        self.searcher.stop(&cwd, id);
        true
    }

    fn forget_files(&mut self) {
        self.files.clear();
        self.matches = 0;
        self.is_old = false;
        self.version += 1;
    }
}
