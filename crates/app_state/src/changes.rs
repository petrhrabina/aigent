//! Actions over the changes in git: the diffs, staging, the commit and throwing changes away.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use domain::{Backend, BackendError, Change, FileEdit, Patch, Result};
use gpui_kit::{AppContext, Context};
use language::Language;

use crate::data::{EditorTab, Loadable, TabKind, ThrowAway};
use crate::loading::{observe, observe_within};
use crate::{AppState, NoticeLevel, update};

/// The hooks of a repository run its tests too, so a commit of minutes is not slow.
pub(crate) const HOOKS: Duration = Duration::from_secs(30 * 60);

impl AppState {
    // Diffs

    pub fn open_diff(&mut self, path: String, cx: &mut Context<Self>) {
        self.note("open diff", &path);
        self.open_tab(path, TabKind::Diff, None, cx);
    }

    /// All changes one under the other.
    pub fn open_all_diffs(&mut self, cx: &mut Context<Self>) {
        self.note("open all diffs", "");
        self.open_tab(EditorTab::ALL.to_string(), TabKind::Diff, None, cx);
    }

    /// The changes of the selected file.
    pub fn open_diff_of_file(&mut self, cx: &mut Context<Self>) {
        let tab = self.data.active_tab().cloned();
        if let Some(tab) = tab.filter(|it| it.kind == TabKind::File) {
            self.note("open diff of file", &tab.path);
            let kind = TabKind::Diff;
            self.show_file(EditorTab { kind, ..tab }, None, cx);
        }
    }

    /// The diff of what Claude has changed in a file. `cwd` is the folder of the thread.
    pub fn open_edit(
        &mut self,
        cwd: &Path,
        edit: &FileEdit,
        cx: &mut Context<Self>,
    ) {
        self.note("open edit", edit.path.display());
        let (cwd, path) = self.data.place_of_file(cwd, &edit.path);
        let known = self.data.tabs.iter().find(|tab| match tab.kind {
            TabKind::Edit(number) => {
                tab.cwd == cwd
                    && tab.path == path
                    && self.data.edits.get(&number) == Some(edit)
            }
            _ => false,
        });
        let tab = known.cloned().unwrap_or_else(|| {
            let last = self.data.edits.keys().max();
            let number = last.map_or(0, |last| last + 1);
            self.data.edits.insert(number, edit.clone());
            let kind = TabKind::Edit(number);
            EditorTab { cwd, path, kind }
        });
        self.show_file(tab, None, cx);
    }

    /// From an edit of Claude to all that its file has against the last commit.
    pub fn open_diff_of_edit(&mut self, cx: &mut Context<Self>) {
        if !self.data.is_edited_file_changed() {
            return;
        }
        if let Some(path) = self.data.file_of_edit().map(str::to_string) {
            self.open_diff(path, cx);
        }
    }

    /// Opens a file of the diff in the selected tab, which can be of another folder than the tools
    /// work over. `line` counts from one.
    pub fn open_file_of_diff(
        &mut self,
        path: String,
        line: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.data.active_tab() else {
            return;
        };
        let (cwd, kind) = (tab.cwd.clone(), TabKind::File);
        self.note("open file of diff", format!("{path}:{line:?}"));
        let reveal = line.map(|line| crate::Reveal::Place(line, 1));
        self.show_file(EditorTab { cwd, path, kind }, reveal, cx);
    }

    /// Loads the diff of the tab. The old one stays in sight until the new one is here, and when they
    /// are the same nothing is drawn. One load goes at a time, so that with files that change all the
    /// time there still is an end of one.
    pub(crate) fn load_diff(&mut self, tab: EditorTab, cx: &mut Context<Self>) {
        const OPERATION: &str = "diff";
        // An edit of Claude is in the conversation, git is not asked.
        let edit = match tab.kind {
            TabKind::Edit(number) => self.data.edits.get(&number).cloned(),
            _ => None,
        };
        if edit.is_none() && !self.offers(domain::Feature::Changes) {
            let error = BackendError::not_offered(OPERATION);
            self.data.diffs.insert(tab, Loadable::Failed(error));
            return self.changed(cx);
        }
        if let Some(load) = &mut self.diff_load
            && load.tab == tab
            && !load.is_over
        {
            load.again = true;
            return;
        }
        if self
            .data
            .diffs
            .get(&tab)
            .is_none_or(|it| it.error().is_some())
        {
            self.data.diffs.insert(tab.clone(), Loadable::Loading);
            self.changed(cx);
        }
        let backend = self.backend();
        let loaded_tab = tab.clone();
        let task = cx.spawn(async move |this, cx| {
            let (cwd, path) = (loaded_tab.cwd.clone(), loaded_tab.path.clone());
            let params = format!("{} {path}", cwd.display());
            let loading = cx.background_spawn(async move {
                let path = (path != EditorTab::ALL).then_some(path.as_str());
                observe(backend.as_ref(), OPERATION, &params, true, |it| match &edit
                {
                    Some(edit) => {
                        it.diff_of_edit(&cwd, path.unwrap_or_default(), edit)
                    }
                    None => it.diff(&cwd, path),
                })
            });
            let loaded = loading.await;
            update(&this, cx, |this, cx| {
                this.diff_loaded(loaded_tab, loaded, cx);
            });
        });
        self.diff_load = Some(DiffLoad {
            tab,
            again: false,
            is_over: false,
            _task: task,
        });
    }

    fn diff_loaded(
        &mut self,
        tab: EditorTab,
        loaded: Result<Patch>,
        cx: &mut Context<Self>,
    ) {
        let again = self.diff_load.as_mut().is_some_and(|load| {
            load.is_over = true;
            load.again
        });
        // Its tab can be closed by now.
        if let Some(shown) = self.data.diffs.get(&tab) {
            let shown = shown.ready().map(Arc::as_ref);
            if !loaded.as_ref().is_ok_and(|new| shown == Some(new)) {
                let loaded = self.loadable("diff", loaded.map(Arc::new), cx);
                let files = loaded.ready().into_iter().flat_map(|it| &it.files);
                let languages = files.map(|file| Language::of_path(&file.path));
                let languages: Vec<_> = languages.collect();
                for language in languages {
                    self.need_grammar(language, cx);
                }
                self.data.diffs.insert(tab.clone(), loaded);
                self.changed(cx);
            }
            if again {
                self.load_diff(tab, cx);
            }
        }
    }

    /// The texts of the folder can be others, so the diff and the marks in sight are looked at again.
    pub(crate) fn patches_changed(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.data.active_tab().cloned() else {
            return;
        };
        match tab.kind {
            TabKind::Diff | TabKind::Edit(_) => self.load_diff(tab, cx),
            TabKind::File => self.look_at_changes(cx),
            TabKind::Workflow(_) => {}
        }
    }

    /// The editor in sight compares its text with the last commit.
    pub(crate) fn look_at_changes(&mut self, cx: &mut Context<Self>) {
        if let Some((_, document)) = self.active_document() {
            document.update(cx, |document, cx| document.look_at_changes(cx));
        }
    }

    /// After a commit or a discarded change there is nothing to compare, so the diff is closed. That
    /// of a text that is not saved stays: git does not list it.
    pub(crate) fn close_stale_diffs(&mut self, cx: &mut Context<Self>) {
        let (Some(cwd), Some(git)) = (self.data.cwd(), self.data.git.ready()) else {
            return;
        };
        let is_stale = |tab: &EditorTab| {
            let of_file = EditorTab {
                kind: TabKind::File,
                ..tab.clone()
            };
            let file = self.data.files.get(&of_file);
            tab.kind == TabKind::Diff
                && tab.cwd == cwd
                && match tab.path.as_str() {
                    EditorTab::ALL => git.changes.is_empty(),
                    path => !git.changes.iter().any(|it| it.path == path),
                }
                && !file.is_some_and(|it| it.state.is_unsaved)
        };
        let stale: Vec<_> = self.data.tabs.iter().map(is_stale).collect();
        if !stale.contains(&true) {
            return;
        }
        let selected = self.data.active_tab().cloned();
        let mut is_stale = stale.into_iter();
        let data = &mut self.data;
        data.tabs.retain(|tab| {
            let is_kept = is_stale.next() != Some(true);
            if !is_kept {
                data.diffs.remove(tab);
            }
            is_kept
        });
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

    // Staging and the commit

    /// Puts the changes into the next commit as they are on the disk now, or takes them out of it.
    pub fn set_staged(
        &mut self,
        changes: &[Change],
        is_staged: bool,
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<_> = changes.iter().flat_map(Change::paths).collect();
        self.note("stage", format!("{}, {is_staged}", named(&paths)));
        // git takes the index as it is when the hooks have ended, so this would get into the commit.
        if self.data.committing || paths.is_empty() {
            return;
        }
        let Some(cwd) = self.data.cwd() else {
            self.nothing_selected::<()>(cx).detach();
            return;
        };
        self.change(
            "The change was not staged",
            "set_staged",
            format!("{} {}, {is_staged}", cwd.display(), named(&paths)),
            move |backend| backend.set_staged(&cwd, &paths, is_staged),
            // The event of the backend loads the changes again.
            |_, (), _| {},
            cx,
        )
        .detach();
    }

    /// Commits what is staged. It takes as long as the hooks of the repository do, the rest of the
    /// window works meanwhile. The answer is whether there is a new commit.
    pub fn commit(
        &mut self,
        message: String,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Task<Result<()>> {
        self.note("commit", &message);
        let Some(cwd) = self.data.cwd() else {
            return self.nothing_selected(cx);
        };
        if self.data.committing {
            let error = BackendError::refused("Another commit is under way");
            return gpui_kit::Task::ready(Err(error));
        }
        self.data.committing = true;
        self.data.commit_error = None;
        self.changed(cx);
        let (backend, folder) = (self.backend(), cwd.clone());
        let ended = cx.background_spawn(async move {
            let params = cwd.display().to_string();
            let commit = |it: &dyn Backend| it.commit(&cwd, &message);
            let backend = backend.as_ref();
            observe_within(HOOKS, backend, "commit", &params, false, commit)
        });
        let (sender, receiver) = futures::channel::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let ended = ended.await;
            update(&this, cx, |this, cx| this.committed(&folder, &ended, cx));
            if sender.send(ended).is_err() {
                tracing::trace!("nobody waits for the end of the commit");
            }
        })
        .detach();
        cx.background_spawn(async move {
            receiver.await.unwrap_or_else(|canceled| {
                Err(BackendError::failed("The commit was interrupted", canceled))
            })
        })
    }

    fn committed(&mut self, cwd: &Path, ended: &Result<()>, cx: &mut Context<Self>) {
        self.data.committing = false;
        match ended {
            Ok(()) => self.show(
                NoticeLevel::Success,
                "Committed",
                "The staged changes are in a new commit.".into(),
                cx,
            ),
            Err(error) => {
                self.report("The commit was not made", error, cx);
                // The panel can be over another folder by now.
                if self.data.cwd().as_deref() == Some(cwd) {
                    self.data.commit_error = Some(error.clone());
                }
            }
        }
        self.changed(cx);
    }

    /// The user has read why the commit was not made.
    pub fn dismiss_commit_error(&mut self, cx: &mut Context<Self>) {
        self.note("dismiss the error of a commit", "");
        self.data.commit_error = None;
        self.changed(cx);
    }

    // Throwing away

    /// Asks whether to bring the files back to the last commit.
    pub fn ask_to_throw_away(
        &mut self,
        changes: Vec<Change>,
        cx: &mut Context<Self>,
    ) {
        self.note("ask to throw away", changes.len());
        let Some(cwd) = self.data.cwd() else {
            self.nothing_selected::<()>(cx).detach();
            return;
        };
        if changes.is_empty() || self.data.committing {
            return;
        }
        let unsaved = changes.iter().filter(|change| {
            let tab = EditorTab {
                cwd: cwd.clone(),
                path: change.path.clone(),
                kind: TabKind::File,
            };
            let file = self.data.files.get(&tab);
            file.is_some_and(|it| it.state.is_unsaved)
        });
        self.data.throw_away = Some(ThrowAway {
            unsaved: unsaved.map(|it| it.path.clone()).collect(),
            cwd,
            changes,
        });
        self.changed(cx);
    }

    /// The answer of the user to [`ThrowAway`].
    pub fn answer_throw_away(&mut self, is_confirmed: bool, cx: &mut Context<Self>) {
        let Some(asked) = self.data.throw_away.take() else {
            return;
        };
        self.note("answer to throw away", is_confirmed);
        self.changed(cx);
        if !is_confirmed {
            return;
        }
        let ThrowAway { cwd, changes, .. } = asked;
        let paths: Vec<_> = changes.iter().flat_map(Change::paths).collect();
        self.change(
            "The changes were not thrown away",
            "throw_away",
            format!("{} {}", cwd.display(), named(&paths)),
            move |backend| backend.throw_away(&cwd, &paths),
            |this, (), cx| {
                this.show(
                    NoticeLevel::Success,
                    "Thrown away",
                    "What the files were is in the Trash.".into(),
                    cx,
                );
            },
            cx,
        )
        .detach();
    }
}

/// The load of a diff, which stays here after its end.
pub(crate) struct DiffLoad {
    tab: EditorTab,
    /// Something has changed since it began.
    again: bool,
    is_over: bool,
    _task: gpui_kit::Task<()>,
}

/// The paths for the log, which thousands of them would flood.
fn named(paths: &[String]) -> String {
    match paths {
        [] => "nothing".to_string(),
        [path] => path.clone(),
        [first, ..] => format!("{first} and {} more", paths.len() - 1),
    }
}
