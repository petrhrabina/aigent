//! The open files: a document for each tab, its save, and the question before a text would be lost.

use std::path::{Path, PathBuf};
use workflow::Draft;

use document::{Document, DocumentState, NotSaved, SaveDue, Wish};
use domain::{BackendError, Result, Worktree};
use futures::future::join_all;
use gpui_kit::{App, AppContext, Context, Entity, Task};
use thread::Thread;
use worktree::Loss;

use crate::data::{
    Answer, EditorTab, Leaving, Loadable, OpenFile, Question, RemovedWorktree,
    TabKind,
};
use crate::loading::observe;
use crate::{AppState, NoticeLevel, update};

/// Nothing of the window would be lost any more, so it can be closed.
#[derive(Clone, Copy, Debug)]
pub struct CloseWindow;

impl AppState {
    // Opening

    /// Opens the document of the tab, unless it is open. An open one is never read anew, or what
    /// the user has written would be gone.
    pub(crate) fn open_document(&mut self, tab: EditorTab, cx: &mut Context<Self>) {
        let file = self.data.files.get(&tab);
        if file.is_some_and(|it| it.document.ready().is_some()) {
            return self.changed(cx);
        }
        let mut file = OpenFile {
            document: Loadable::Loading,
            state: DocumentState::default(),
            opening: None,
            watch: None,
            waiting: Vec::new(),
        };
        if self.offers(domain::Feature::Files) {
            let backend = self.backend();
            let (cwd, path) = (tab.cwd.clone(), tab.path.clone());
            let params = format!("{} {path}", cwd.display());
            let tab = tab.clone();
            file.opening = Some(cx.spawn(async move |this, cx| {
                let opened = cx.background_spawn(async move {
                    observe(
                        backend.as_ref(),
                        "open_document",
                        &params,
                        false,
                        |it| it.open_document(&cwd, &path),
                    )
                });
                let opened = opened.await;
                update(&this, cx, |this, cx| {
                    let document = opened.map(|opened| {
                        let (cwd, path) = (tab.cwd.clone(), tab.path.clone());
                        let backend = this.backend();
                        let servers = this.servers.as_ref();
                        let known = servers
                            .map_or_default(|it| it.read(cx).of_file(&cwd, &path));
                        cx.new(|cx| {
                            let mut document =
                                Document::new(backend, cwd, path, opened);
                            for told in &known {
                                document.take_diagnostics(told, cx);
                            }
                            document.set_autosave(this.autosave(cx), cx);
                            document
                        })
                    });
                    this.document_opened(&tab, document, cx);
                    this.changed(cx);
                });
            }));
        } else {
            file.document =
                Loadable::Failed(BackendError::not_offered("open_document"));
        }
        self.data.files.insert(tab, file);
        self.changed(cx);
    }

    fn document_opened(
        &mut self,
        tab: &EditorTab,
        document: Result<Entity<Document>>,
        cx: &mut Context<Self>,
    ) {
        let document = self.loadable("open_document", document, cx);
        let watch = document.ready().map(|document| {
            let (of_state, of_wish) = (tab.clone(), tab.clone());
            let of_save = tab.clone();
            [
                cx.subscribe(document, move |this, _, state: &DocumentState, cx| {
                    if let Some(file) = this.data.files.get_mut(&of_state) {
                        file.state = state.clone();
                        this.changed(cx);
                    }
                }),
                cx.subscribe(document, move |this, document, wish: &Wish, cx| {
                    this.on_wish(&of_wish, &document, wish, cx);
                }),
                // Nobody has asked for it, so it does not change the text under the user's hand.
                cx.subscribe(document, move |this, _, _: &SaveDue, cx| {
                    tracing::debug!(
                        path = of_save.path,
                        "a file is saved by itself"
                    );
                    let tabs = vec![of_save.clone()];
                    this.save_documents(tabs, false, cx).detach();
                }),
            ]
        });
        if let Some(document) = document.ready() {
            let document = document.read(cx);
            if document.state().too_large.is_none() {
                self.need_grammar(document.language(), cx);
            }
        }
        // Its tab can only be there: closing it ends the load.
        if let Some(file) = self.data.files.get_mut(tab) {
            if let Some(document) = document.ready() {
                file.state = document.read(cx).state().clone();
            }
            file.document = document;
            file.watch = watch;
            for waiting in file.waiting.drain(..) {
                if waiting.send(()).is_err() {
                    tracing::trace!("nobody waits for the file any more");
                }
            }
        }
    }

    /// The open document of the file, if there is one.
    pub(crate) fn document(
        &self,
        cwd: PathBuf,
        path: String,
    ) -> Option<Entity<Document>> {
        let kind = TabKind::File;
        self.document_of(&EditorTab { cwd, path, kind })
    }

    fn document_of(&self, tab: &EditorTab) -> Option<Entity<Document>> {
        self.data.files.get(tab)?.document.ready().cloned()
    }

    pub(crate) fn documents_in(&self, cwd: &Path) -> Vec<Entity<Document>> {
        let files = self.data.files.iter().filter(|(tab, _)| tab.cwd == cwd);
        files
            .filter_map(|(_, file)| file.document.ready().cloned())
            .collect()
    }

    /// Nobody has watched the files for a while, as when their folder was gone.
    pub(crate) fn look_at_files(&mut self, cx: &mut Context<Self>) {
        for file in self.data.files.values() {
            if let Some(document) = file.document.ready() {
                document.update(cx, document::Document::read_disk);
            }
        }
    }

    // Saving

    /// Saves the file or the workflow of the selected tab.
    pub fn save_file(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.data.active_tab().cloned() else {
            return;
        };
        self.note("save file", self.tab_name(&tab, cx));
        self.save_tabs(vec![tab], cx).detach();
    }

    /// Saves all that is unsaved. A file that was removed under a clean text is left so.
    pub fn save_all_files(&mut self, cx: &mut Context<Self>) {
        let unsaved = |tab: &&EditorTab| {
            if let TabKind::Workflow(number) = tab.kind {
                let draft = self.draft(number, cx);
                return draft.is_some_and(Draft::is_unsaved);
            }
            let file = self.data.files.get(tab);
            file.is_some_and(|it| it.state.is_unsaved)
        };
        let tabs = self.data.tabs.iter().filter(unsaved);
        let tabs: Vec<_> = tabs.cloned().collect();
        self.note("save all files", tabs.len());
        self.save_tabs(tabs, cx).detach();
    }

    /// Saves the documents and the workflows of the tabs and tells of those that were not saved. The
    /// answer is the first of them.
    fn save_tabs(
        &mut self,
        tabs: Vec<EditorTab>,
        cx: &mut Context<Self>,
    ) -> Task<Option<EditorTab>> {
        self.save_documents(tabs, self.settings(cx).editor.format_on_save, cx)
    }

    /// As [`Self::save_tabs`], `formats` says whether the texts are formatted first.
    fn save_documents(
        &mut self,
        tabs: Vec<EditorTab>,
        formats: bool,
        cx: &mut Context<Self>,
    ) -> Task<Option<EditorTab>> {
        let drafts = tabs.iter().filter_map(|tab| match tab.kind {
            TabKind::Workflow(number) => Some((tab.clone(), number)),
            _ => None,
        });
        let drafts: Vec<_> = drafts.collect();
        let drafts = drafts.into_iter().filter_map(|(tab, number)| {
            let end = self.save_workflow(number, cx)?;
            Some((tab, end))
        });
        let drafts: Vec<_> = drafts.collect();
        let saves: Vec<_> = tabs
            .into_iter()
            .filter_map(|tab| {
                let document = self.document_of(&tab)?;
                let end = document.update(cx, |document, cx| {
                    document.set_formats_on_save(formats);
                    document.save(cx)
                });
                Some(async move { (tab, end.await) })
            })
            .collect();
        cx.spawn(async move |this, cx| {
            let mut first = None;
            for (tab, end) in join_all(saves).await {
                let error = match end {
                    Ok(Ok(())) => continue,
                    Ok(Err(error)) => error,
                    Err(_) => {
                        tracing::debug!(
                            path = tab.path,
                            "closed while it was saved"
                        );
                        continue;
                    }
                };
                update(&this, cx, |_, cx| Self::tell_not_saved(&tab, error, cx));
                first.get_or_insert(tab);
            }
            for (tab, end) in drafts {
                // It has told why.
                if !end.await {
                    first.get_or_insert(tab);
                }
            }
            first
        })
    }

    /// The document has written it to the log. What the user can do is above its text.
    fn tell_not_saved(tab: &EditorTab, error: NotSaved, cx: &mut Context<Self>) {
        let (level, message) = match error {
            NotSaved::Refused => (
                NoticeLevel::Warning,
                "Another program has changed it on the disk. Choose which text to keep."
                    .to_string(),
            ),
            NotSaved::Broken(message) => (
                NoticeLevel::Error,
                format!("The disk has only a part of it: {message}"),
            ),
            NotSaved::Failed(error) => (NoticeLevel::Error, error.message),
        };
        Self::show(level, &format!("{} was not saved", tab.name()), message, cx);
    }

    // The formatting

    /// Formats the file of the selected tab, or only what is selected in it.
    pub fn format_file(&mut self, only_selected: bool, cx: &mut Context<Self>) {
        let Some((tab, document)) = self.active_document() else {
            return;
        };
        let detail = format!("{}, only selected: {only_selected}", tab.path);
        self.note("format file", detail);
        let formatted =
            document.update(cx, |document, cx| document.format(only_selected, cx));
        cx.spawn(async move |this, cx| {
            if let Err(why) = formatted.await {
                update(&this, cx, |_, cx| {
                    let title = format!("{} was not formatted", tab.name());
                    Self::show(NoticeLevel::Warning, &title, why, cx);
                });
            }
        })
        .detach();
    }

    // The answers to a trouble with the disk, for the file of the selected tab

    /// Writes the text over what is on the disk.
    pub fn overwrite_file(&mut self, cx: &mut Context<Self>) {
        let Some((tab, document)) = self.active_document() else {
            return;
        };
        self.note("overwrite file", &tab.path);
        document.update(cx, document::Document::keep_mine);
        self.save_tabs(vec![tab], cx).detach();
    }

    /// Goes on with the text of the editor, a later save writes it.
    pub fn keep_file(&mut self, cx: &mut Context<Self>) {
        if let Some((tab, document)) = self.active_document() {
            self.note("keep the text of the editor", &tab.path);
            document.update(cx, document::Document::keep_mine);
        }
    }

    /// Puts the text of the disk in place of that of the editor. An undo takes it back.
    pub fn load_file_from_disk(&mut self, cx: &mut Context<Self>) {
        if let Some((tab, document)) = self.active_document() {
            self.note("load file from disk", &tab.path);
            document.update(cx, document::Document::take_disk);
        }
    }

    /// Looks at the file again, as whether it can be written now.
    pub fn check_file(&mut self, cx: &mut Context<Self>) {
        if let Some((tab, document)) = self.active_document() {
            self.note("check file", &tab.path);
            document.update(cx, document::Document::read_disk);
        }
    }

    pub(crate) fn active_document(&self) -> Option<(EditorTab, Entity<Document>)> {
        let tab = self.data.active_tab()?;
        Some((tab.clone(), self.document_of(tab)?))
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

    /// Does what closes files or ends threads, once nothing would be lost by it: a save under way ends
    /// first, and the user is asked about the unsaved files, the threads where Claude works, the programs
    /// in terminals and the runs of workflows.
    pub(crate) fn leave(&mut self, leaving: Leaving, cx: &mut Context<Self>) {
        if self.data.question.is_some() || self.leaving.is_some() {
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
            return self.look_at_worktree(removed.worktree.clone(), cx);
        }
        self.ask_or_go(leaving, None, cx);
    }

    /// Asks git what would be lost with the worktree, and then the user.
    fn look_at_worktree(&mut self, worktree: Worktree, cx: &mut Context<Self>) {
        let id = worktree.id.clone();
        let looking = self.worktrees.update(cx, |it, cx| it.loss(id, cx));
        self.leaving = Some(cx.spawn(async move |this, cx| {
            let loss = looking.await;
            update(&this, cx, |this, cx| {
                this.leaving = None;
                match loss {
                    Ok(loss) => {
                        let leaving = Leaving::RemovedWorktree(RemovedWorktree {
                            worktree: worktree.clone(),
                            agreed: None,
                        });
                        this.ask_or_go(leaving, Some((worktree, loss)), cx);
                    }
                    Err(error) => {
                        this.forget_given_up();
                        let title = "The worktree cannot be removed";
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
        let files = asked.iter().map(|(tab, _)| match tab.kind {
            TabKind::Workflow(_) => self.tab_name(tab, cx),
            _ => tab.path.clone(),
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
                    && let Some((_, loss)) = worktree
                {
                    let with_branch = answer == Answer::DiscardWithBranch;
                    removed.agreed = Some((loss, with_branch));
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

    /// The tabs of files that it closes.
    fn closed_by(&self, leaving: &Leaving) -> Vec<&EditorTab> {
        let selected = self.data.workspace.as_ref().map(|it| &it.id);
        let is_closed = |tab: &&EditorTab| match leaving {
            Leaving::Tab(closed) => *tab == closed,
            Leaving::Workspace(next) => selected != Some(&next.id),
            Leaving::RemovedWorkspace(id) => selected == Some(id),
            // The main folder can have a file of it open too, as its folder is mostly inside.
            Leaving::RemovedWorktree(it) => {
                tab.cwd.join(&tab.path).starts_with(&it.worktree.cwd)
            }
            Leaving::Window => true,
            Leaving::Terminal(_) => false,
        };
        self.data.tabs.iter().filter(is_closed).collect()
    }

    /// The files whose text is nowhere else, with its number.
    fn at_risk(
        &self,
        leaving: &Leaving,
        cx: &Context<Self>,
    ) -> Vec<(EditorTab, u64)> {
        let closed = self.closed_by(leaving).into_iter();
        let at_risk = closed.filter_map(|tab| {
            if let TabKind::Workflow(number) = tab.kind {
                let draft = self.draft(number, cx)?;
                let is_at_risk = draft.is_unsaved();
                return is_at_risk.then(|| (tab.clone(), draft.revision()));
            }
            let document = self.document_of(tab)?;
            let document = document.read(cx);
            let is_at_risk = document.state().is_only_here;
            is_at_risk.then(|| (tab.clone(), document.revision()))
        });
        at_risk.collect()
    }

    /// The threads whose Claude it ends in the middle of something, but for those the user has given up.
    fn ended_by(&self, leaving: &Leaving, cx: &App) -> Vec<Thread> {
        let mut threads = match leaving {
            Leaving::Window => self.busy_threads(None, cx),
            Leaving::RemovedWorkspace(id) => self.busy_threads(Some(id), cx),
            Leaving::RemovedWorktree(it) => {
                let mut threads = self.busy_threads(None, cx);
                threads.retain(|thread| thread.cwd.starts_with(&it.worktree.cwd));
                threads
            }
            // Claude goes on when the window shows something else.
            Leaving::Tab(_) | Leaving::Terminal(_) | Leaving::Workspace(_) => {
                Vec::new()
            }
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
        let closed = self.closed_by(leaving).into_iter();
        let documents: Vec<_> =
            closed.filter_map(|tab| self.document_of(tab)).collect();
        let saves = documents
            .into_iter()
            .filter_map(|it| it.update(cx, |document, _| document.wait_for_save()));
        saves.collect()
    }

    /// Whether the workspace has a text that is nowhere else, so nothing may close it by itself.
    pub(crate) fn has_unsaved(&self, cx: &App) -> bool {
        self.data.files.values().any(|it| it.state.is_only_here)
            || self.has_unsaved_draft(cx)
    }

    /// Whether the selected tab has something to save.
    #[must_use]
    pub fn can_save(&self, cx: &App) -> bool {
        let draft = self.active_draft(cx);
        self.active_file().is_some_and(|it| it.state.can_save())
            || draft.is_some_and(|(_, it)| it.is_unsaved() && !it.is_saving)
    }

    /// Whether some tab has something to save.
    #[must_use]
    pub fn has_unsaved_files(&self, cx: &App) -> bool {
        self.data.files.values().any(|it| it.state.is_unsaved)
            || self.has_unsaved_draft(cx)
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
            Leaving::Workspace(workspace) => self.show_workspace(workspace, cx),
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
                // All of its tabs and terminals: what is open there would start its proxy again.
                self.close_given_up(&leaving, cx);
                let closed = self.closed_by(&leaving).into_iter().cloned();
                for tab in closed.collect::<Vec<_>>() {
                    self.remove_tab(&tab, cx);
                }
                self.delete_worktree(removed, cx);
            }
        }
    }

    /// The user has given their texts up, so no one is asked about them again.
    fn close_given_up(&mut self, leaving: &Leaving, cx: &mut Context<Self>) {
        for (tab, _) in self.at_risk(leaving, cx) {
            self.remove_tab(&tab, cx);
        }
        for terminal in self.terminals_closed_by(leaving, cx) {
            self.end_terminal(terminal, cx);
        }
    }
}
