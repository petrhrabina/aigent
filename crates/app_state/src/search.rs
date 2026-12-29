//! Search in the contents of files and in their names, in the folder the tools work over.

use std::path::PathBuf;
use std::sync::Arc;

use domain::{
    BackendError, ErrorKind, FileMatches, SearchEnd, SearchId, SearchQuery,
};
use gpui_kit::{AppContext as _, Context};

use crate::data::{Loadable, Panel, SearchState, TabKind};
use crate::loading::Slot;
use crate::{AppState, update};

/// How many files the palette gets for one query, the best ones.
const MOST_FILES: usize = 100;

/// The paths of all files of a folder, for the palette. They are read once, and again only after
/// the watch has told of a change.
#[derive(Default)]
pub(crate) struct FileList {
    cwd: Option<PathBuf>,
    paths: Option<Arc<Vec<String>>>,
    /// Nothing has changed since the last read of it began.
    is_current: bool,
    is_loading: bool,
}

impl AppState {
    // The contents

    /// Searches in the contents of files, which ends the search before.
    pub fn search(&mut self, query: SearchQuery, cx: &mut Context<Self>) {
        // What the user searches for is not written down.
        self.note(
            "search",
            format!(
                "case {}, word {}, regex {}",
                query.is_case_sensitive, query.is_whole_word, query.is_regex
            ),
        );
        self.data.search_query = query;
        self.reload(Slot::Search, cx);
    }

    /// Searches for a plain text from the palette, unless its results are here already.
    pub fn search_plain(&mut self, text: String, cx: &mut Context<Self>) {
        let is_here = self.data.search_query.text == text
            && self.data.search.state != SearchState::Stopped;
        if !is_here {
            let query = SearchQuery {
                text,
                ..SearchQuery::default()
            };
            self.search(query, cx);
        }
    }

    pub(crate) fn start_search(&mut self, cx: &mut Context<Self>) {
        self.end_search();
        let query = self.data.search_query.clone();
        let search = &mut self.data.search;
        if query.text.is_empty() {
            search.forget_files();
            search.state = SearchState::Idle;
            self.changed(cx);
            return;
        }
        let Some(cwd) = self.data.cwd() else { return };
        let id = SearchId::new();
        let search = &mut self.data.search;
        search.state = SearchState::Running;
        search.is_old = true;
        search.running = Some((cwd.clone(), id));
        self.load(
            Slot::Search,
            "search_text",
            cwd.display().to_string(),
            false,
            move |backend| backend.search_text(&cwd, &query, id),
            move |this, started, cx| {
                if let Err(error) = started
                    && this.data.search.is_running(id)
                {
                    this.search_failed(error, cx);
                }
            },
            cx,
        );
    }

    fn search_failed(&mut self, error: BackendError, cx: &mut Context<Self>) {
        if error.kind != ErrorKind::NotOffered {
            self.report("The files cannot be searched", &error, cx);
        }
        let search = &mut self.data.search;
        search.running = None;
        search.forget_files();
        search.state = SearchState::Failed(error);
    }

    pub(crate) fn on_text_found(
        &mut self,
        id: SearchId,
        files: Vec<FileMatches>,
        end: Option<SearchEnd>,
        cx: &mut Context<Self>,
    ) {
        let search = &mut self.data.search;
        // What an older search had on its way.
        if !search.is_running(id) {
            return;
        }
        if search.is_old {
            search.forget_files();
        }
        let lines = files.iter().flat_map(|it| &it.lines);
        search.matches += lines.map(|it| it.ranges.len()).sum::<usize>();
        search.files.extend(files);
        search.version += 1;
        if let Some(end) = end {
            search.running = None;
            search.state = match end {
                SearchEnd::All => SearchState::Done { has_more: false },
                SearchEnd::Limit => SearchState::Done { has_more: true },
                SearchEnd::BadPattern(reason) => SearchState::BadPattern(reason),
            };
        }
        self.changed(cx);
    }

    /// Ends the search that runs, if there is one. What it has found stays.
    fn end_search(&mut self) -> bool {
        let Some((cwd, id)) = self.data.search.running.take() else {
            return false;
        };
        // One that has not started yet will not.
        self.loads.remove(&Slot::Search);
        self.backend.stop_search(&cwd, id);
        true
    }

    /// The palette is closed. Its search goes on only for the panel.
    pub fn leave_search(&mut self, cx: &mut Context<Self>) {
        if !self.is_search_seen && self.end_search() {
            self.data.search.state = SearchState::Stopped;
            self.changed(cx);
        }
    }

    /// A search that nobody sees does not run. Is called after each change of the state.
    pub(crate) fn follow_search_panel(&mut self, cx: &mut Context<Self>) {
        let is_seen =
            !self.data.is_sidebar_collapsed && self.shown_panel() == Panel::Search;
        if std::mem::replace(&mut self.is_search_seen, is_seen) == is_seen {
            return;
        }
        if is_seen && self.data.search.state == SearchState::Stopped {
            self.reload(Slot::Search, cx);
        } else if !is_seen && self.end_search() {
            self.data.search.state = SearchState::Stopped;
        }
    }

    /// The tools work over another folder now, so all that was found is of no use.
    pub(crate) fn search_elsewhere(&mut self, cx: &mut Context<Self>) {
        self.end_search();
        self.data.search.forget_files();
        if !self.data.search_query.text.is_empty() {
            self.data.search.state = SearchState::Stopped;
            if self.is_search_seen {
                self.reload(Slot::Search, cx);
            }
        }
        if let Some(query) = self.data.file_query.clone() {
            self.find_files(query, cx);
        }
    }

    /// After a switch of the workspace nothing is searched for.
    pub(crate) fn forget_search(&mut self) {
        self.end_search();
        self.data.search_query = SearchQuery::default();
        self.data.search.forget_files();
        self.data.search.state = SearchState::Idle;
        self.forget_found_files();
    }

    // The names

    /// Finds files by the letters of their path, the best first, until [`Self::stop_finding_files`].
    /// An empty query finds none, but the list of files is loaded for the next one.
    pub fn find_files(&mut self, query: String, cx: &mut Context<Self>) {
        if self.data.file_query.is_none() {
            self.note("find files", "");
        }
        self.data.file_query = Some(query);
        let cwd = self.data.cwd();
        if self.file_list.cwd != cwd {
            self.loads.remove(&Slot::FileList);
            self.file_list = FileList {
                cwd,
                ..FileList::default()
            };
        }
        if !self.file_list.is_current {
            self.load_file_list(cx);
        }
        self.match_files(cx);
    }

    /// The palette is closed, nobody wants the files any more. Their list stays.
    pub fn stop_finding_files(&mut self, cx: &mut Context<Self>) {
        if self.data.file_query.is_some() {
            self.forget_found_files();
            self.changed(cx);
        }
    }

    fn forget_found_files(&mut self) {
        self.data.file_query = None;
        self.data.found_files = Loadable::Ready(Vec::new());
        self.loads.remove(&Slot::FoundFiles);
        let list = &mut self.file_list;
        // One that could not be read is read again with the next palette.
        list.is_current &= list.is_loading || list.paths.is_some();
    }

    /// Files came or went in the folder.
    pub(crate) fn files_changed(&mut self, cwd: &PathBuf, cx: &mut Context<Self>) {
        if self.file_list.cwd.as_ref() == Some(cwd) {
            self.file_list.is_current = false;
            if self.data.file_query.is_some() {
                self.load_file_list(cx);
            }
        }
    }

    pub(crate) fn load_file_list(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.file_list.cwd.clone() else {
            return;
        };
        // One that is loaded ends first, or changes that come all the time would let none end.
        if self.file_list.is_loading {
            return;
        }
        self.file_list.is_loading = true;
        self.file_list.is_current = true;
        self.load(
            Slot::FileList,
            "file_paths",
            cwd.display().to_string(),
            false,
            move |backend| backend.file_paths(&cwd),
            |this, listing, cx| {
                this.file_list.is_loading = false;
                match listing {
                    Ok(listing) => {
                        this.report_partial("file_paths", &listing.problems, cx);
                        this.file_list.paths = Some(Arc::new(listing.items));
                        if this.data.file_query.is_some() {
                            this.match_files(cx);
                            if !this.file_list.is_current {
                                this.load_file_list(cx);
                            }
                        }
                    }
                    Err(error) => {
                        this.file_list.paths = None;
                        this.data.found_files =
                            this.loadable("file_paths", Err(error), cx);
                    }
                }
            },
            cx,
        );
    }

    /// Matches the files with the query in the background. What was found for the last one stays
    /// meanwhile.
    pub(crate) fn match_files(&mut self, cx: &mut Context<Self>) {
        let query = self.data.file_query.clone().unwrap_or_default();
        let is_empty = self.data.found_files.items().is_empty();
        let Some(paths) = self.file_list.paths.clone() else {
            if self.file_list.is_loading {
                self.data.found_files = Loadable::Loading;
            }
            self.changed(cx);
            return;
        };
        if query.is_empty() {
            self.loads.remove(&Slot::FoundFiles);
            self.data.found_files = Loadable::Ready(Vec::new());
            self.changed(cx);
            return;
        }
        if is_empty {
            self.data.found_files = Loadable::Loading;
        }
        let task = cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move {
                let texts = paths.iter().map(String::as_str);
                let best = text_util::fuzzy::best(&query, texts, MOST_FILES);
                best.into_iter().map(|at| paths[at].clone()).collect()
            });
            let found = found.await;
            update(&this, cx, |this, cx| {
                this.data.found_files = Loadable::Ready(found);
                this.changed(cx);
            });
        });
        self.loads.insert(Slot::FoundFiles, task);
        self.changed(cx);
    }

    /// Opens a file and selects `length` characters at a place, which counts from one.
    pub fn open_match(
        &mut self,
        path: String,
        (line, column): (usize, usize),
        length: usize,
        cx: &mut Context<Self>,
    ) {
        self.note("open file", format!("{path}:{line}:{column}"));
        if self.data.cwd().is_some() {
            self.open_tab(path, TabKind::File, Some(line), cx);
            self.data.reveal = Some(crate::Reveal::Place(line, column));
            self.data.reveal_length = length;
        }
    }
}
