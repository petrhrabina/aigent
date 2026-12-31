//! Actions over code: tabs of files, search and the history. Those over git are in `changes`, over
//! terminals and tasks in `terminals`.

use document::Documents;
use std::path::Path;

use gpui_kit::Context;
use worktree::WorktreeId;

use crate::WindowState;
use crate::data::{
    EditorTab, FilePlace, Leaving, Location, Panel, Reveal, TabKind, View,
};

/// How many places the history keeps.
const HISTORY_LIMIT: usize = 50;

/// How many tabs the palette remembers.
const RECENT_LIMIT: usize = 50;

impl WindowState {
    // The folder the tools work over

    /// `None` is the main folder of the workspace.
    pub fn select_root(&mut self, root: Option<WorktreeId>, cx: &mut Context<Self>) {
        self.note("select root", format!("{root:?}"));
        self.data.wanted_root = None;
        self.set_root(root, cx);
        self.changed(cx);
    }

    /// The tools follow Claude: the open thread switches the folder to its own.
    pub(crate) fn follow(&mut self, cwd: &Path, cx: &mut Context<Self>) {
        // Until the worktrees are known, nobody can say whether it is one.
        let is_known = self.worktrees(cx).ready().is_some();
        self.data.wanted_root = (!is_known).then(|| cwd.to_path_buf());
        if !is_known {
            return;
        }
        let mut worktrees = self.worktrees(cx).items().iter();
        let worktree = worktrees.find(|it| it.cwd == cwd && !it.missing);
        let root = worktree.map(|it| it.id.clone());
        self.set_root(root, cx);
    }

    /// Is called with a new list of worktrees. The tools go to the one that waited for it, and leave one
    /// that is gone.
    pub(crate) fn keep_root(&mut self, cx: &mut Context<Self>) {
        if self.worktrees(cx).ready().is_some()
            && let Some(wanted) = self.data.wanted_root.take()
        {
            return self.follow(&wanted, cx);
        }
        let Some(root) = self.data.root.clone() else {
            return;
        };
        // A list that cannot be read has none either, and the tools have to be somewhere.
        let is_there = self.find_worktree(&root, cx).is_some_and(|it| !it.missing);
        if !is_there {
            tracing::debug!(
                root = root.as_str(),
                "the worktree of the tools is gone"
            );
            self.set_root(None, cx);
        }
    }

    /// Tells the parts over which folders the window works, when they are others.
    pub(crate) fn tell_folders(&mut self) {
        let main = self.data.workspace.as_ref().map(|it| it.cwd.clone());
        // A tab can be of another folder than the tools work over.
        let of_tab = self.data.active_tab().map(|it| it.cwd.clone());
        let all = main.into_iter().chain(self.data.cwd()).chain(of_tab);
        let mut folders = Vec::new();
        for folder in all {
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        if folders != self.told_folders {
            self.folders.watch(&folders);
            self.told_folders = folders;
        }
    }

    pub(crate) fn set_root(
        &mut self,
        root: Option<WorktreeId>,
        cx: &mut Context<Self>,
    ) {
        if self.data.root == root {
            return;
        }
        let worktree = root.as_ref().and_then(|it| self.find_worktree(it, cx));
        self.data.root_cwd = worktree.map(|it| it.cwd.clone());
        self.data.root = root;
        self.show_changes(cx);
        self.show_tasks(cx);
        self.show_files(cx);
        self.search_elsewhere(cx);
    }

    /// The files of another workspace. Nobody is asked here any more, see [`Leaving`].
    pub(crate) fn forget_tabs(&mut self, cx: &mut Context<Self>) {
        self.data.tabs.clear();
        if let Some(documents) = &self.documents {
            documents.update(cx, Documents::close_all);
        }
        self.diffs.clear();
        self.data.edits.clear();
        self.close_draft(None, cx);
        self.data.tab = None;
    }

    /// After a switch of the workspace nothing of the previous one may stay, but for its tabs.
    pub(crate) fn forget_code(&mut self, cx: &mut Context<Self>) {
        let data = &mut self.data;
        data.root = None;
        data.root_cwd = None;
        data.throw_away = None;
        data.back.clear();
        data.forward.clear();
        data.location = Location::default();
        self.forget_places(cx);
    }

    // The tabs of the center

    /// Opens a file of the folder that the tools work over, or goes to its tab.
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
            self.nothing_selected(cx);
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

    /// Goes to the tab with this index.
    pub fn select_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        self.note("select tab", index);
        self.show_tab(index, None, cx);
    }

    /// To the next tab or the one before. After the last one is the page, which is the first.
    pub fn step_tab(&mut self, is_next: bool, cx: &mut Context<Self>) {
        let count = self.data.tabs.len() + 1;
        let now = self.data.tab.map_or(0, |tab| tab + 1);
        let step = if is_next { 1 } else { count - 1 };
        match ((now + step) % count).checked_sub(1) {
            Some(file) => self.select_tab(file, cx),
            None => self.select_page_tab(cx),
        }
    }

    fn show_tab(
        &mut self,
        index: usize,
        reveal: Option<Reveal>,
        cx: &mut Context<Self>,
    ) {
        self.data.tab = Some(index);
        let tab = self.data.tabs.get(index).cloned();
        // A draft is gone with its tab, so nobody can come back to it.
        let is_kept = |tab: &EditorTab| !matches!(tab.kind, TabKind::Workflow(_));
        if let Some(tab) = tab.filter(is_kept) {
            self.data.recent_tabs.retain(|it| *it != tab);
            self.data.recent_tabs.insert(0, tab);
            self.data.recent_tabs.truncate(RECENT_LIMIT);
        }
        self.data.reveal = reveal;
        self.data.reveal_length = 0;
        self.changed(cx);
        self.load_tab(cx);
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
        self.data.reveal_length = 0;
        self.changed(cx);
    }

    /// Returns the place the editor is to jump to and forgets it. Nothing is redrawn, as the editor
    /// calls this while it draws itself.
    pub fn take_reveal(&mut self) -> Option<Reveal> {
        self.data.reveal.take()
    }

    /// Returns how many characters it is to select there, and forgets that.
    pub fn take_reveal_length(&mut self) -> usize {
        std::mem::take(&mut self.data.reveal_length)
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
        if let (Some(documents), Some(file)) = (&self.documents, tab.file()) {
            documents.update(cx, |it, cx| it.close(&file, cx));
        }
        self.diffs.remove(tab);
        if let TabKind::Edit(number) = tab.kind {
            self.data.edits.remove(&number);
        }
        if let TabKind::Workflow(number) = tab.kind {
            self.close_draft(Some(number), cx);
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

    /// Returns to where the user was before.
    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        self.note("go back", "");
        if let Some(location) = self.data.back.pop() {
            self.data.forward.push(self.place_now(cx));
            self.travel(location, cx);
        }
    }

    /// Goes again to where [`Self::go_back`] has returned from.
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

        match self.data.view.clone() {
            View::Workflow(workflow) => {
                self.show_workflow(workflow, cx);
                self.changed(cx);
            }
            View::Overview
            | View::Page { .. }
            | View::Project
            | View::Problems
            | View::Settings => {}
        }
    }

    /// Loads the contents of the selected tab of a file or a diff.
    pub(crate) fn load_tab(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.data.active_tab().cloned() else {
            return;
        };
        match tab.kind {
            TabKind::File => {
                self.open_document(&tab, cx);
                self.look_at_changes(cx);
            }
            TabKind::Diff | TabKind::Edit(_) => self.load_diff(&tab, cx),
            TabKind::Workflow(number) => {
                self.look_at_draft(number, cx);
            }
        }
    }
}
