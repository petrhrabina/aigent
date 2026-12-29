//! Actions over code: tabs of files, search and the history. Those over git are in `changes`, over
//! terminals and tasks in `terminals`.

use std::path::Path;

use domain::{SearchQuery, WorktreeId};
use gpui_kit::Context;

use crate::AppState;
use crate::data::{
    EditorTab, FilePlace, Leaving, Loadable, Location, Panel, Reveal, TabKind, View,
};
use crate::loading::Slot;

/// How many places the history keeps.
const HISTORY_LIMIT: usize = 50;

impl AppState {
    // The folder the tools work over

    /// `None` is the main folder of the workspace.
    pub fn select_root(&mut self, root: Option<WorktreeId>, cx: &mut Context<Self>) {
        self.note("select root", format!("{root:?}"));
        self.set_root(root, cx);
        self.changed(cx);
    }

    /// The tools follow Claude: the open thread switches the folder to its own.
    pub(crate) fn follow(&mut self, cwd: &Path, cx: &mut Context<Self>) {
        let mut worktrees = self.data.worktrees.items().iter();
        let worktree = worktrees.find(|it| it.cwd == cwd && !it.missing);
        let root = worktree.map(|it| it.id.clone());
        self.set_root(root, cx);
    }

    fn set_root(&mut self, root: Option<WorktreeId>, cx: &mut Context<Self>) {
        if self.data.root == root {
            return;
        }
        self.data.root = root;
        self.data.git = Loadable::Loading;
        self.data.commit_error = None;
        for slot in [Slot::Git, Slot::Tasks, Slot::CodeProblems] {
            self.reload(slot, cx);
        }
        if !self.data.search_query.text.is_empty() {
            self.reload(Slot::Search, cx);
        }
        if !self.data.file_query.is_empty() {
            self.reload(Slot::FoundFiles, cx);
        }
    }

    /// The files of another workspace. Nobody is asked here any more, see [`Leaving`].
    pub(crate) fn forget_tabs(&mut self) {
        self.data.tabs.clear();
        self.data.files.clear();
        self.data.diffs.clear();
        self.data.edits.clear();
        self.data.tab = None;
    }

    /// After a switch of the workspace nothing of the previous one may stay, but for its tabs.
    pub(crate) fn forget_code(&mut self) {
        let data = &mut self.data;
        data.root = None;
        data.git = Loadable::Loading;
        data.commit_error = None;
        data.throw_away = None;
        data.tasks = Loadable::Loading;
        data.code_problems = Loadable::Loading;
        data.search_query = SearchQuery::default();
        data.search = Loadable::Ready(Vec::new());
        data.file_query.clear();
        data.found_files = Loadable::Ready(Vec::new());
        data.back.clear();
        data.forward.clear();
        data.location = Location::default();
        self.loads.remove(&Slot::Search);
        self.loads.remove(&Slot::FoundFiles);
    }

    // The tabs of the center

    pub fn open_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.note("open file", &path);
        self.open_tab(path, TabKind::File, None, cx);
    }

    /// Opens a file and jumps to a line, which counts from one.
    pub fn open_file_at(
        &mut self,
        path: String,
        line: usize,
        cx: &mut Context<Self>,
    ) {
        self.note("open file", format!("{path}:{line}"));
        self.open_tab(path, TabKind::File, Some(line), cx);
    }

    pub(crate) fn open_tab(
        &mut self,
        path: String,
        kind: TabKind,
        line: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(cwd) = self.data.cwd() else {
            self.nothing_selected::<()>(cx).detach();
            return;
        };
        let reveal = line.map(|line| Reveal::Place(line, 1));
        self.show_file(EditorTab { cwd, path, kind }, reveal, cx);
    }

    /// Shows the tab, a new one when there is none yet.
    pub(crate) fn show_file(
        &mut self,
        tab: EditorTab,
        reveal: Option<Reveal>,
        cx: &mut Context<Self>,
    ) {
        let index = self.data.tabs.iter().position(|it| *it == tab);
        let index = index.unwrap_or_else(|| {
            self.data.tabs.push(tab);
            self.data.tabs.len() - 1
        });
        self.show_tab(index, reveal, cx);
    }

    /// Goes from a file back to the page. The open files stay.
    pub fn select_page_tab(&mut self, cx: &mut Context<Self>) {
        self.note("select page tab", "");
        self.data.tab = None;
        self.changed(cx);
    }

    pub fn select_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        self.note("select tab", index);
        self.show_tab(index, None, cx);
    }

    fn show_tab(
        &mut self,
        index: usize,
        reveal: Option<Reveal>,
        cx: &mut Context<Self>,
    ) {
        self.data.tab = Some(index);
        self.data.reveal = reveal;
        self.changed(cx);
        self.reload(Slot::File, cx);
    }

    /// Jumps to a place in the file of the selected tab.
    pub fn go_to_line(
        &mut self,
        line: usize,
        column: usize,
        cx: &mut Context<Self>,
    ) {
        self.note("go to line", format!("{line}:{column}"));
        self.data.reveal = Some(Reveal::Place(line, column));
        self.changed(cx);
    }

    /// Returns the place the editor is to jump to and forgets it. Nothing is redrawn, as the editor
    /// calls this while it draws itself.
    pub fn take_reveal(&mut self) -> Option<Reveal> {
        self.data.reveal.take()
    }

    /// Closes the tab. When its text is not saved, the user is asked first.
    pub fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        self.note("close tab", index);
        if let Some(tab) = self.data.tabs.get(index).cloned() {
            self.leave(Leaving::Tab(tab), cx);
        }
    }

    pub(crate) fn remove_tab(&mut self, tab: &EditorTab, cx: &mut Context<Self>) {
        let Some(index) = self.data.tabs.iter().position(|it| it == tab) else {
            return;
        };
        self.data.tabs.remove(index);
        self.data.files.remove(tab);
        self.data.diffs.remove(tab);
        if let TabKind::Edit(number) = tab.kind {
            self.data.edits.remove(&number);
        }
        let Some(selected) = self.data.tab else {
            // The tab of the page is selected, and it stays so.
            self.changed(cx);
            return;
        };
        // A selected tab that is closed gives the selection to its neighbour on the left.
        let next = if selected >= index {
            selected.saturating_sub(1)
        } else {
            selected
        };
        self.after_tabs_changed(next, cx);
    }

    /// Shows the tab, if it is still there.
    pub(crate) fn select(&mut self, tab: &EditorTab, cx: &mut Context<Self>) {
        if let Some(index) = self.data.tabs.iter().position(|it| it == tab) {
            self.show_tab(index, None, cx);
        }
    }

    pub(crate) fn after_tabs_changed(
        &mut self,
        next: usize,
        cx: &mut Context<Self>,
    ) {
        if self.data.tabs.is_empty() {
            // After the last file the tab of the page is left.
            self.data.tab = None;
            self.changed(cx);
        } else {
            self.show_tab(next.min(self.data.tabs.len() - 1), None, cx);
        }
    }

    // Search

    /// Finds files by a part of the path, for the palette. Without a query it finds nothing.
    pub fn find_files(&mut self, query: String, cx: &mut Context<Self>) {
        self.note("find files", &query);
        self.data.file_query = query;
        if self.data.file_query.is_empty() {
            self.loads.remove(&Slot::FoundFiles);
            self.data.found_files = Loadable::Ready(Vec::new());
            self.changed(cx);
        } else {
            self.reload(Slot::FoundFiles, cx);
        }
    }

    pub fn search(&mut self, query: SearchQuery, cx: &mut Context<Self>) {
        self.note("search", format!("{query:?}"));
        self.data.search_query = query;
        if self.data.search_query.text.is_empty() {
            // Dropping the task ends the search that runs.
            self.loads.remove(&Slot::Search);
            self.data.search = Loadable::Ready(Vec::new());
            self.changed(cx);
        } else {
            self.reload(Slot::Search, cx);
        }
    }

    // The history

    /// Keeps the place the user has just left. Is called after each change of the state.
    pub(crate) fn remember_location(&mut self) {
        let now = Location {
            project: self.data.project.clone(),
            view: self.data.view.clone(),
            file: None,
        };
        if now == self.data.location {
            return;
        }
        let before = std::mem::replace(&mut self.data.location, now);
        if std::mem::take(&mut self.is_travelling) {
            return;
        }
        self.keep_place(before);
    }

    /// Adds a place that the arrow back returns to.
    pub(crate) fn keep_place(&mut self, place: Location) {
        self.data.back.push(place);
        self.data.forward.clear();
        if self.data.back.len() > HISTORY_LIMIT {
            self.data.back.remove(0);
        }
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        self.note("go back", "");
        if let Some(location) = self.data.back.pop() {
            self.data.forward.push(self.place_now(cx));
            self.travel(location, cx);
        }
    }

    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        self.note("go forward", "");
        if let Some(location) = self.data.forward.pop() {
            self.data.back.push(self.place_now(cx));
            self.travel(location, cx);
        }
    }

    fn travel(&mut self, location: Location, cx: &mut Context<Self>) {
        // A jump within the code leaves the page as it is, so there is nothing to keep out.
        self.is_travelling = location.project != self.data.location.project
            || location.view != self.data.location.view;
        self.data.project = location.project;
        self.set_view(location.view);
        // The menu of a project belongs to it, the tools (Explorer, search) stay open.
        self.data.panel = match (&self.data.project, self.data.panel) {
            (Some(_), Panel::Main) => Panel::Project,
            (None, Panel::Project | Panel::ProjectPages) => Panel::Main,
            (_, panel) => panel,
        };
        self.changed(cx);
        if let Some(FilePlace { tab, line, column }) = location.file {
            self.show_file(tab, Some(Reveal::Place(line, column)), cx);
        }

        if self.data.project.is_some() {
            self.reload(Slot::Context, cx);
        }
        match self.data.view.clone() {
            View::Page { .. } => self.reload(Slot::Page, cx),
            View::Workflow(workflow) => {
                self.show_workflow(workflow);
                self.changed(cx);
            }
            View::Overview | View::Project | View::Problems => {}
        }
    }
}
