//! What the window decides about the search: when it is seen, over which folder it goes, and where what it
//! found is opened. The search itself is in [`Contents`] and [`Names`].

use std::path::Path;

use diagnostics::Failure;
use gpui_kit::{App, Context};
use search::{Contents, Names, Search};

use crate::WindowState;
use crate::data::{Panel, TabKind};

impl WindowState {
    /// Draws what is found and tells of what cannot be searched.
    pub(crate) fn follow_search(search: &Search, cx: &mut Context<Self>) {
        let Search { contents, names } = search;
        cx.observe(contents, |this, _, cx| this.changed(cx))
            .detach();
        cx.subscribe(contents, |this, _, error, cx| {
            this.report("The files cannot be searched", error, cx);
        })
        .detach();
        cx.observe(names, |this, _, cx| this.changed(cx)).detach();
        cx.subscribe(names, |this, _, incomplete, cx| {
            for error in &incomplete.errors {
                if incomplete.is_partial {
                    this.report_once("file_paths", error, cx);
                } else {
                    this.report(
                        "Cannot load: file_paths",
                        error as &dyn Failure,
                        cx,
                    );
                }
            }
        })
        .detach();
    }

    /// `None` when the window cannot search.
    #[must_use]
    pub fn search(&self) -> Option<&Search> {
        self.search.as_ref()
    }

    /// Whether there is a folder whose files can be searched.
    #[must_use]
    pub fn offers_search(&self) -> bool {
        let workspace = self.data.workspace.as_ref();
        self.search.is_some() && workspace.is_some_and(|it| !it.missing)
    }

    /// The palette is closed, so its search is left.
    pub fn leave_search(&mut self, cx: &mut Context<Self>) {
        if let Some(search) = &self.search {
            search.names.update(cx, Names::stop);
            search.contents.update(cx, Contents::leave);
        }
    }

    /// Tells the search whether its panel is in sight. Is called after each change of the state.
    pub(crate) fn follow_search_panel(&mut self, cx: &mut Context<Self>) {
        let is_seen =
            !self.data.is_sidebar_collapsed && self.shown_panel() == Panel::Search;
        if let Some(search) = &self.search {
            let contents = search.contents.clone();
            contents.update(cx, |it, cx| it.set_seen(is_seen, cx));
        }
    }

    /// The tools work over another folder.
    pub(crate) fn search_elsewhere(&mut self, cx: &mut Context<Self>) {
        let cwd = self.data.cwd().filter(|_| self.offers_search());
        let left_out = self.settings(cx).files.left_out.clone();
        if let Some(Search { contents, names }) = &self.search {
            contents.update(cx, |it, cx| {
                it.set_left_out(left_out.clone());
                it.show(cwd.clone(), cx);
            });
            names.update(cx, |it, cx| {
                it.set_left_out(left_out, cx);
                it.show(cwd, cx);
            });
        }
    }

    /// Another workspace is shown, so nothing is searched for.
    pub(crate) fn forget_search(&mut self, cx: &mut Context<Self>) {
        if let Some(search) = &self.search {
            search.names.update(cx, Names::stop);
            search.contents.update(cx, Contents::forget);
        }
        self.search_elsewhere(cx);
    }

    /// The user wants to see other files in no list.
    pub(crate) fn leave_out(&mut self, cx: &mut Context<Self>) {
        self.show_files(cx);
        let left_out = self.settings(cx).files.left_out.clone();
        if let Some(Search { contents, names }) = &self.search {
            contents.update(cx, |it, _| it.set_left_out(left_out.clone()));
            names.update(cx, |it, cx| it.set_left_out(left_out, cx));
        }
    }

    /// Files came or went in the folder.
    pub(crate) fn files_changed(&mut self, cwd: &Path, cx: &mut Context<Self>) {
        if let Some(search) = &self.search {
            search.names.update(cx, |it, cx| it.files_changed(cwd, cx));
        }
    }

    /// For the journal of problems.
    pub(crate) fn search_snapshot(&self, cx: &App) -> serde_json::Value {
        let search = self.search.as_ref();
        search.map_or(serde_json::Value::Null, |it| {
            serde_json::json!({
                "contents": it.contents.read(cx).summary(),
                "names": it.names.read(cx).found().summary(),
            })
        })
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
