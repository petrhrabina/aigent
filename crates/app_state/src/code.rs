//! Actions over code: tabs of files, search, git, tasks, terminals and the history.

use std::path::Path;

use domain::{Result, SearchQuery, TerminalId, WorktreeId};
use gpui_kit::{Context, Task};

use crate::data::{EditorTab, Leaving, Loadable, Location, Panel, TabKind, View};
use crate::loading::Slot;
use crate::{AppState, NoticeLevel};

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
        self.data.tab = None;
    }

    /// After a switch of the workspace nothing of the previous one may stay, but for its tabs.
    pub(crate) fn forget_code(&mut self) {
        let data = &mut self.data;
        data.root = None;
        data.git = Loadable::Loading;
        data.tasks = Loadable::Loading;
        data.code_problems = Loadable::Loading;
        data.terminals = Loadable::Loading;
        data.terminal = None;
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

    pub fn open_diff(&mut self, path: String, cx: &mut Context<Self>) {
        self.note("open diff", &path);
        self.open_tab(path, TabKind::Diff, None, cx);
    }

    fn open_tab(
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
        let tab = EditorTab { cwd, path, kind };
        let index = self.data.tabs.iter().position(|it| *it == tab);
        let index = index.unwrap_or_else(|| {
            self.data.tabs.push(tab);
            self.data.tabs.len() - 1
        });
        self.show_tab(index, line, cx);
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
        line: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.data.tab = Some(index);
        self.data.reveal = line.map(|line| (line, 1));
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
        self.data.reveal = Some((line, column));
        self.changed(cx);
    }

    /// Returns the place the editor is to jump to and forgets it. Nothing is redrawn, as the editor
    /// calls this while it draws itself.
    pub fn take_reveal(&mut self) -> Option<(usize, usize)> {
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

    fn after_tabs_changed(&mut self, next: usize, cx: &mut Context<Self>) {
        if self.data.tabs.is_empty() {
            // After the last file the tab of the page is left.
            self.data.tab = None;
            self.changed(cx);
        } else {
            self.show_tab(next.min(self.data.tabs.len() - 1), None, cx);
        }
    }

    /// After a commit or a discarded change there is nothing to compare, so the diff is closed.
    pub(crate) fn close_stale_diffs(&mut self, cx: &mut Context<Self>) {
        let (Some(cwd), Some(git)) = (self.data.cwd(), self.data.git.ready()) else {
            return;
        };
        let changed: Vec<_> = git.changes.iter().map(|it| it.path.clone()).collect();
        let selected = self.data.active_tab().cloned();
        let count = self.data.tabs.len();
        self.data.tabs.retain(|tab| {
            tab.kind != TabKind::Diff
                || tab.cwd != cwd
                || changed.contains(&tab.path)
        });
        if self.data.tabs.len() == count {
            return;
        }
        let Some(selected) = selected else {
            // The tab of the page is selected, and it stays so.
            return;
        };
        match self.data.tabs.iter().position(|it| *it == selected) {
            // The selected tab stayed, it only moved.
            Some(index) => self.data.tab = Some(index),
            None => {
                self.after_tabs_changed(self.data.tabs.len().saturating_sub(1), cx)
            }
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

    // Git

    pub fn set_staged(
        &mut self,
        path: String,
        is_staged: bool,
        cx: &mut Context<Self>,
    ) {
        self.note("stage", format!("{path}, {is_staged}"));
        let Some(cwd) = self.data.cwd() else {
            self.nothing_selected::<()>(cx).detach();
            return;
        };
        self.change(
            "The change was not staged",
            "set_staged",
            format!("{} {path}, {is_staged}", cwd.display()),
            move |backend| backend.set_staged(&cwd, &path, is_staged),
            // The event of the backend loads the changes again.
            |_, (), _| {},
            cx,
        )
        .detach();
    }

    pub fn commit(
        &mut self,
        message: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        self.note("commit", &message);
        let Some(cwd) = self.data.cwd() else {
            return self.nothing_selected(cx);
        };
        self.change(
            "The commit was not made",
            "commit",
            format!("{} {message}", cwd.display()),
            move |backend| backend.commit(&cwd, &message),
            |this, (), cx| {
                this.show(
                    NoticeLevel::Success,
                    "Committed",
                    "The staged changes are in a new commit.".into(),
                    cx,
                );
            },
            cx,
        )
    }

    // Terminals and tasks

    /// Shows or hides the bottom panel. The first opening makes a terminal.
    pub fn toggle_bottom(&mut self, cx: &mut Context<Self>) {
        self.data.is_bottom_open = !self.data.is_bottom_open;
        self.note("toggle bottom panel", self.data.is_bottom_open);
        let is_empty = self.data.terminals.ready().is_some_and(Vec::is_empty);
        if self.data.is_bottom_open && is_empty {
            self.start_terminal(None, cx);
        }
        self.changed(cx);
    }

    pub fn open_terminal(&mut self, cx: &mut Context<Self>) {
        self.note("open terminal", "");
        self.start_terminal(None, cx);
    }

    /// Runs a task of the Taskfile in a new terminal.
    pub fn run_task(&mut self, task: String, cx: &mut Context<Self>) {
        self.note("run task", &task);
        self.start_terminal(Some(task), cx);
    }

    fn start_terminal(&mut self, task: Option<String>, cx: &mut Context<Self>) {
        let workspace = self.data.workspace.as_ref().map(|it| it.id.clone());
        let (Some(workspace), Some(cwd)) = (workspace, self.data.cwd()) else {
            self.nothing_selected::<()>(cx).detach();
            return;
        };
        self.data.is_bottom_open = true;
        self.change(
            "The terminal was not opened",
            "open_terminal",
            format!("{} {task:?}", cwd.display()),
            move |backend| backend.open_terminal(&workspace, &cwd, task.as_deref()),
            |this, terminal, cx| {
                this.data.terminal = Some(terminal);
                this.reload(Slot::Terminals, cx);
            },
            cx,
        )
        .detach();
    }

    pub fn select_terminal(&mut self, terminal: TerminalId, cx: &mut Context<Self>) {
        self.note("select terminal", &terminal);
        self.data.terminal = Some(terminal);
        self.changed(cx);
    }

    pub fn close_terminal(&mut self, terminal: TerminalId, cx: &mut Context<Self>) {
        self.note("close terminal", &terminal);
        self.change(
            "The terminal was not closed",
            "close_terminal",
            terminal.to_string(),
            move |backend| backend.close_terminal(&terminal),
            |this, (), cx| this.reload(Slot::Terminals, cx),
            cx,
        )
        .detach();
    }

    /// The line is in the log too, the output could not be repeated without it.
    pub fn write_terminal(
        &mut self,
        terminal: TerminalId,
        line: String,
        cx: &mut Context<Self>,
    ) {
        self.note("write to terminal", format!("{terminal}: {line}"));
        self.change(
            "The terminal did not take the line",
            "write_terminal",
            terminal.to_string(),
            move |backend| backend.write_terminal(&terminal, &line),
            |this, (), cx| this.reload(Slot::Terminals, cx),
            cx,
        )
        .detach();
    }

    /// The selected terminal may be gone, then the last one is selected.
    pub(crate) fn keep_terminal_selected(&mut self, _: &mut Context<Self>) {
        let terminals = self.data.terminals.items();
        let is_listed = |id: &TerminalId| terminals.iter().any(|it| it.id == *id);
        if !self.data.terminal.as_ref().is_some_and(is_listed) {
            self.data.terminal = terminals.last().map(|it| it.id.clone());
        }
    }

    // The history

    /// Keeps the place the user has just left. Is called after each change of the state.
    pub(crate) fn remember_location(&mut self) {
        let now = Location {
            project: self.data.project.clone(),
            view: self.data.view.clone(),
        };
        if now == self.data.location {
            return;
        }
        let before = std::mem::replace(&mut self.data.location, now);
        if std::mem::take(&mut self.is_travelling) {
            return;
        }
        self.data.back.push(before);
        self.data.forward.clear();
        if self.data.back.len() > HISTORY_LIMIT {
            self.data.back.remove(0);
        }
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        self.note("go back", "");
        if let Some(location) = self.data.back.pop() {
            self.data.forward.push(self.data.location.clone());
            self.travel(location, cx);
        }
    }

    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        self.note("go forward", "");
        if let Some(location) = self.data.forward.pop() {
            self.data.back.push(self.data.location.clone());
            self.travel(location, cx);
        }
    }

    fn travel(&mut self, location: Location, cx: &mut Context<Self>) {
        self.is_travelling = true;
        self.data.project = location.project;
        self.set_view(location.view);
        // The menu of a project belongs to it, the tools (Explorer, search) stay open.
        self.data.panel = match (&self.data.project, self.data.panel) {
            (Some(_), Panel::Main) => Panel::Project,
            (None, Panel::Project | Panel::ProjectPages) => Panel::Main,
            (_, panel) => panel,
        };
        self.changed(cx);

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
