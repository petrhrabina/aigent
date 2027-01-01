//! The save of what the tabs have, and the question before a text or a work would be lost.

use workflow::Draft;

use document::DocumentState;
use futures::future::join_all;
use gpui_kit::{App, Context, Task};
use thread::Thread;
use workspace::{Workspace, WorkspaceId};
use worktree::{Loss, Worktree, WorktreeId};

use crate::data::{
    Agreed, Answer, Desk, EditorTab, Leaving, Question, RemovedWorktree, TabKind,
    TabOf,
};
use crate::{WindowState, update};

/// Nothing of the window would be lost any more, so it can be closed.
#[derive(Clone, Copy, Debug)]
pub struct CloseWindow;

impl WindowState {
    // Saving

    /// Saves the file or the workflow of the selected tab.
    pub fn save_file(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.data.active_tab().cloned() else {
            return;
        };
        self.note("save file", self.tab_name(&tab, cx));
        self.save_tabs(vec![tab], cx).detach();
    }

    /// Saves all that is unsaved, in the workspaces out of sight too. A file that was removed under a clean
    /// text is left so.
    pub fn save_all_files(&mut self, cx: &mut Context<Self>) {
        let is_unsaved = |tab: &EditorTab| {
            if let TabKind::Workflow(number) = tab.kind {
                let draft = self.draft(number, cx);
                return draft.is_some_and(Draft::is_unsaved);
            }
            let file = self.file_of(tab, cx);
            file.is_some_and(|it| it.state.is_unsaved)
        };
        let mut tabs = Vec::new();
        for tab in self.data.desks().flat_map(|it| &it.tabs) {
            // One folder can be in two workspaces.
            if is_unsaved(tab) && !tabs.contains(tab) {
                tabs.push(tab.clone());
            }
        }
        self.note("save all files", tabs.len());
        self.save_tabs(tabs, cx).detach();
    }

    /// Saves the files and the workflows of the tabs and tells of those that were not saved. The answer is
    /// the first of them.
    pub(crate) fn save_tabs(
        &mut self,
        tabs: Vec<EditorTab>,
        cx: &mut Context<Self>,
    ) -> Task<Option<EditorTab>> {
        let formats = self.settings(cx).editor.format_on_save;
        let files = tabs.iter().filter_map(EditorTab::file).collect();
        let documents = self.documents.as_ref();
        let files =
            documents.map(|it| it.update(cx, |it, cx| it.save(files, formats, cx)));
        let drafts = tabs.into_iter().filter_map(|tab| match tab.kind {
            TabKind::Workflow(number) => {
                let end = self.save_workflow(number, cx)?;
                Some((tab, end))
            }
            _ => None,
        });
        let drafts: Vec<_> = drafts.collect();
        cx.spawn(async move |_, _| {
            let mut first = match files {
                Some(files) => files.await.map(EditorTab::of),
                None => None,
            };
            for (tab, end) in drafts {
                // It has told why.
                if !end.await {
                    first.get_or_insert(tab);
                }
            }
            first
        })
    }

    // Closing

    /// Closes the window. Returns whether it can be done at once, or else
    /// [`CloseWindow`] says when.
    pub fn close_window(&mut self, cx: &mut Context<Self>) -> bool {
        self.note("close window", "");
        let is_safe = self.at_risk(&Leaving::Window, cx).is_empty()
            && self.saving(&Leaving::Window, cx).is_empty()
            && self.ended_by(&Leaving::Window, cx).is_empty()
            && self.programs_ended_by(&Leaving::Window, cx).is_empty()
            && self.runs_ended_by(&Leaving::Window, cx).is_empty();
        if !is_safe {
            self.leave(Leaving::Window, cx);
        }
        is_safe
    }

    /// Ends the application: closes its only window, as [`Self::close_window`] can.
    pub fn quit(&mut self, cx: &mut Context<Self>) {
        self.note("quit", "");
        if self.close_window(cx) {
            cx.emit(CloseWindow);
        }
    }

    /// Whether something waits for an answer or for a save, and must not find another workspace then.
    pub(crate) fn is_leaving(&self) -> bool {
        self.data.question.is_some() || self.leaving.is_some()
    }

    /// Does what closes files or ends threads, once nothing would be lost by it: a save under way ends
    /// first, and the user is asked about the unsaved files, the threads where Claude works, the programs
    /// in terminals and the runs of workflows.
    pub(crate) fn leave(&mut self, leaving: Leaving, cx: &mut Context<Self>) {
        if self.is_leaving() {
            tracing::debug!(?leaving, "another question waits for its answer");
            return;
        }
        // The end of the process would cut a write in the middle.
        let saves = self.saving(&leaving, cx);
        if !saves.is_empty() {
            self.leaving = Some(cx.spawn(async move |this, cx| {
                join_all(saves).await;
                update(&this, cx, |this, cx| {
                    this.leaving = None;
                    this.leave(leaving, cx);
                });
            }));
            return;
        }
        // What is in a worktree only git can say, so it is asked first.
        if let Leaving::RemovedWorktree(removed) = &leaving
            && removed.agreed.is_none()
        {
            return self.look_at_worktree(removed.workspace.clone(), cx);
        }
        self.ask_or_go(leaving, None, cx);
    }

    /// Asks git what would be lost with the worktree, and then the user.
    fn look_at_worktree(&mut self, workspace: Workspace, cx: &mut Context<Self>) {
        let id = WorktreeId::new(workspace.cwd.to_string_lossy());
        let main = workspace.main.clone();
        let looking = self.worktrees.update(cx, |it, cx| it.loss(main, id, cx));
        self.leaving = Some(cx.spawn(async move |this, cx| {
            let loss = looking.await;
            update(&this, cx, |this, cx| {
                this.leaving = None;
                match loss {
                    Ok(loss) => {
                        let agreed = None;
                        let removed = RemovedWorktree { workspace, agreed };
                        let leaving = Leaving::RemovedWorktree(removed.into());
                        this.ask_or_go(leaving, Some(loss), cx);
                    }
                    Err(error) => {
                        this.forget_given_up();
                        let title = "The worktree cannot be deleted";
                        this.report(title, &error, cx);
                    }
                }
            });
        }));
    }

    /// Asks when something would be lost, and always about a worktree.
    fn ask_or_go(
        &mut self,
        leaving: Leaving,
        worktree: Option<(Worktree, Loss)>,
        cx: &mut Context<Self>,
    ) {
        let asked = self.at_risk(&leaving, cx);
        let threads = self.ended_by(&leaving, cx);
        let programs = self.programs_ended_by(&leaving, cx);
        let runs = self.runs_ended_by(&leaving, cx);
        if worktree.is_none()
            && asked.is_empty()
            && threads.is_empty()
            && programs.is_empty()
            && runs.is_empty()
        {
            return self.go(leaving, cx);
        }
        let files = asked.iter().map(|(tab, _)| {
            let name = match tab.kind {
                TabKind::Workflow(_) => self.tab_name(tab, cx),
                _ => tab.path.clone(),
            };
            self.with_workspace(name, tab)
        });
        let files: Vec<_> = files.collect();
        // The names of the threads are private.
        let (of_claude, of_terminals) = (threads.len(), programs.len());
        let detail = format!(
            "{files:?}, {of_claude} threads, {of_terminals} programs, {} runs",
            runs.len()
        );
        self.note("asked about what would be lost", detail);
        self.data.question = Some(Question {
            files,
            threads,
            programs,
            runs,
            worktree,
            leaving,
            asked,
        });
        self.changed(cx);
    }

    /// The answer of the user to [`Question`].
    pub fn answer(&mut self, answer: Answer, cx: &mut Context<Self>) {
        let Some(question) = self.data.question.take() else {
            return;
        };
        self.note("answer about what would be lost", format!("{answer:?}"));
        let Question {
            mut leaving,
            asked,
            threads,
            programs,
            runs,
            worktree,
            ..
        } = question;
        self.given_up_runs.extend(runs.into_iter().map(|it| it.run));
        self.given_up.extend(threads.into_iter().map(|it| it.id));
        let programs = programs.into_iter().map(|it| it.terminal);
        self.given_up_terminals.extend(programs);
        match answer {
            Answer::Cancel => self.forget_given_up(),
            Answer::Discard | Answer::DiscardWithBranch => {
                // What has become unsaved since was not on the list.
                let now = self.at_risk(&leaving, cx);
                let is_same = now.iter().all(|it| asked.contains(it))
                    && self.ended_by(&leaving, cx).is_empty()
                    && self.programs_ended_by(&leaving, cx).is_empty()
                    && self.runs_ended_by(&leaving, cx).is_empty();
                if is_same
                    && let Leaving::RemovedWorktree(removed) = &mut leaving
                    && let Some((worktree, loss)) = worktree
                {
                    removed.agreed = Some(Agreed {
                        worktree,
                        loss,
                        with_branch: answer == Answer::DiscardWithBranch,
                    });
                }
                if is_same {
                    self.go(leaving, cx);
                } else {
                    self.leave(leaving, cx);
                }
            }
            Answer::Save => {
                let tabs = asked.into_iter().map(|(tab, _)| tab).collect();
                let saving = self.save_tabs(tabs, cx);
                self.leaving = Some(cx.spawn(async move |this, cx| {
                    let failed = saving.await;
                    update(&this, cx, |this, cx| {
                        this.leaving = None;
                        match failed {
                            // It stays open and the user sees why.
                            Some(tab) => {
                                this.forget_given_up();
                                this.select(&tab, cx);
                            }
                            None => this.leave(leaving, cx),
                        }
                    });
                }));
            }
        }
        self.changed(cx);
    }

    pub(crate) fn forget_given_up(&mut self) {
        self.given_up.clear();
        self.given_up_terminals.clear();
        self.given_up_runs.clear();
    }

    /// The tabs that it closes, in whatever workspace they are.
    fn closed_by(&self, leaving: &Leaving) -> Vec<TabOf> {
        let is_closed = |desk: &Desk, tab: &EditorTab| match leaving {
            Leaving::Tab(closed) => {
                desk.is_of(&closed.workspace) && *tab == closed.tab
            }
            Leaving::RemovedWorkspace(id) => desk.goes_with(id),
            // Another workspace can have a file of it open too, as its folder is mostly inside of the main
            // one. A workflow is in no folder.
            Leaving::RemovedWorktree(it) => {
                desk.is_of(&it.workspace.id)
                    || !matches!(tab.kind, TabKind::Workflow(_))
                        && tab.cwd.join(&tab.path).starts_with(&it.workspace.cwd)
            }
            Leaving::Window => true,
            Leaving::Terminal(_) => false,
        };
        let mut closed = Vec::new();
        for desk in self.data.desks() {
            let Some(workspace) = &desk.workspace else {
                continue;
            };
            let tabs = desk.tabs.iter().filter(|tab| is_closed(desk, tab));
            closed.extend(tabs.map(|tab| TabOf {
                workspace: workspace.id.clone(),
                tab: tab.clone(),
            }));
        }
        closed
    }

    /// The files whose text is nowhere else, with its number. One that another workspace goes on showing is
    /// not among them.
    fn at_risk(
        &self,
        leaving: &Leaving,
        cx: &Context<Self>,
    ) -> Vec<(EditorTab, u64)> {
        let closed = self.closed_by(leaving);
        let mut at_risk: Vec<(EditorTab, u64)> = Vec::new();
        for TabOf { tab, .. } in &closed {
            let stays = || {
                let all = self.data.desks().filter(|it| it.tabs.contains(tab));
                all.count() > closed.iter().filter(|it| it.tab == *tab).count()
            };
            if let Some(revision) = self.only_here(tab, cx)
                && at_risk.iter().all(|(it, _)| it != tab)
                && !stays()
            {
                at_risk.push((tab.clone(), revision));
            }
        }
        at_risk
    }

    /// The number of the text of the tab, when it is nowhere else.
    fn only_here(&self, tab: &EditorTab, cx: &Context<Self>) -> Option<u64> {
        if let TabKind::Workflow(number) = tab.kind {
            let draft = self.draft(number, cx).filter(|it| it.is_unsaved())?;
            return Some(draft.revision());
        }
        let document = self.document_of(tab, cx)?;
        let document = document.read(cx);
        document.state().is_only_here.then(|| document.revision())
    }

    /// The threads whose Claude it ends in the middle of something, but for those the user has given up.
    fn ended_by(&self, leaving: &Leaving, cx: &App) -> Vec<Thread> {
        let mut threads = match leaving {
            Leaving::Window => self.busy_threads(None, cx),
            // None are with a worktree, where Claude goes on.
            Leaving::RemovedWorkspace(id) => self.busy_threads(Some(id), cx),
            Leaving::RemovedWorktree(it) => {
                let mut threads = self.busy_threads(None, cx);
                threads.retain(|thread| thread.cwd.starts_with(&it.workspace.cwd));
                threads
            }
            Leaving::Tab(_) | Leaving::Terminal(_) => Vec::new(),
        };
        threads.retain(|it| !self.given_up.contains(&it.id));
        threads.sort_by_key(|it| it.created);
        threads
    }

    /// The ends of the saves that are under way.
    fn saving(
        &self,
        leaving: &Leaving,
        cx: &mut Context<Self>,
    ) -> Vec<impl Future + use<>> {
        let closed = self.closed_by(leaving);
        let documents = closed.iter().filter_map(|it| self.document_of(&it.tab, cx));
        let documents: Vec<_> = documents.collect();
        let saves = documents
            .into_iter()
            .filter_map(|it| it.update(cx, |document, _| document.wait_for_save()));
        saves.collect()
    }

    fn any_file(&self, is_it: impl Fn(&DocumentState) -> bool, cx: &App) -> bool {
        let documents = self.documents.as_ref();
        documents
            .is_some_and(|it| it.read(cx).files().any(|(_, it)| is_it(&it.state)))
    }

    /// Whether the workspace has a text that is nowhere else, so nothing may close it by itself.
    pub(crate) fn would_lose(
        &self,
        workspace: &WorkspaceId,
        cx: &Context<Self>,
    ) -> bool {
        let leaving = Leaving::RemovedWorkspace(workspace.clone());
        !self.at_risk(&leaving, cx).is_empty()
    }

    /// The name of a tab with its workspace, when that is out of sight.
    pub(crate) fn with_workspace(&self, name: String, tab: &EditorTab) -> String {
        let mut desks = self.data.desks();
        let holder = desks.find(|it| it.tabs.contains(tab));
        let holder = holder.and_then(|it| it.workspace.as_ref());
        match holder {
            Some(workspace) if !self.data.is_of(&workspace.id) => {
                format!("{name} in {}", workspace.name)
            }
            _ => name,
        }
    }

    /// Whether the selected tab has something to save.
    #[must_use]
    pub fn can_save(&self, cx: &App) -> bool {
        let draft = self.active_draft(cx);
        self.active_file(cx).is_some_and(|it| it.state.can_save())
            || draft.is_some_and(|(_, it)| it.is_unsaved() && !it.is_saving)
    }

    /// Whether some tab has something to save, in whatever workspace.
    #[must_use]
    pub fn has_unsaved_files(&self, cx: &App) -> bool {
        self.any_file(|it| it.is_unsaved, cx) || self.has_unsaved_draft(cx)
    }

    /// The name on the tab.
    #[must_use]
    pub fn tab_name(&self, tab: &EditorTab, cx: &App) -> String {
        match tab.kind {
            TabKind::Workflow(number) => {
                let draft = self.draft(number, cx);
                draft.map_or("Workflow", Draft::name).to_string()
            }
            _ => tab.name().to_string(),
        }
    }

    /// Nothing is lost any more, or the user wants it so.
    fn go(&mut self, leaving: Leaving, cx: &mut Context<Self>) {
        match leaving {
            Leaving::Tab(tab) => self.remove_tab(&tab, cx),
            Leaving::Terminal(id) => self.end_terminal(id, cx),
            Leaving::Window => {
                // The end of the application asks once more, and finds nothing to lose.
                self.forget_tabs(cx);
                cx.emit(CloseWindow);
            }
            Leaving::RemovedWorkspace(ref id) => {
                self.forget_given_up();
                let id = id.clone();
                self.close_given_up(&leaving, cx);
                self.forget_workspace(id, cx);
            }
            Leaving::RemovedWorktree(ref removed) => {
                let removed = removed.clone();
                // All of its tabs and terminals: what is open there would start its language
                // servers again.
                self.close_given_up(&leaving, cx);
                for tab in self.closed_by(&leaving) {
                    self.remove_tab(&tab, cx);
                }
                self.remove_worktree(*removed, cx);
            }
        }
    }

    /// The user has given their texts up, so no one is asked about them again.
    fn close_given_up(&mut self, leaving: &Leaving, cx: &mut Context<Self>) {
        let at_risk = self.at_risk(leaving, cx);
        for closed in self.closed_by(leaving) {
            if at_risk.iter().any(|(tab, _)| *tab == closed.tab) {
                self.remove_tab(&closed, cx);
            }
        }
        for terminal in self.terminals_closed_by(leaving, cx) {
            self.end_terminal(terminal, cx);
        }
    }
}
