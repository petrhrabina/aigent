//! What the window decides about the changes in git: which diffs are open, and what is asked before
//! changes are thrown away. The changes themselves are in [`Changes`].

use std::path::Path;
use std::sync::Arc;

use diagnostics::Failure;
use git::{Change, Changes, Diff, Event, Patch, Status};
use gpui_kit::{App, AppContext, Context, Entity, Subscription};
use language::Language;
use transcript::FileEdit;

use crate::data::{EditorTab, TabKind, ThrowAway};
use crate::{NoticeLevel, WindowState};

/// The patch of a diff, with the error of git.
type Shown = loadable::Loadable<Arc<Patch>, git::Error>;

/// The diff of an open tab.
pub(crate) struct OpenDiff {
    diff: Entity<Diff>,
    _watches: [Subscription; 2],
}

impl WindowState {
    /// Joins the changes to the window.
    pub(crate) fn follow_changes(changes: &Entity<Changes>, cx: &mut Context<Self>) {
        cx.observe(changes, |this, _, cx| this.changed(cx)).detach();
        cx.subscribe(changes, |this, _, event, cx| match event {
            Event::Read => this.close_stale_diffs(cx),
            Event::Patches(cwd) => {
                let tab = this.data.active_tab();
                if tab.is_some_and(|tab| tab.cwd == *cwd) {
                    this.patches_changed(cx);
                }
            }
            Event::Committed => Self::show(
                NoticeLevel::Success,
                "Committed",
                "The staged changes are in a new commit.".into(),
                cx,
            ),
            Event::ThrownAway => Self::show(
                NoticeLevel::Success,
                "Thrown away",
                "What the files were is in the Trash.".into(),
                cx,
            ),
            Event::Failed { what, error } => {
                this.report(what, error as &dyn Failure, cx);
            }
        })
        .detach();
    }

    /// The changes of the folder that the tools work over. `None` when the window has no git.
    #[must_use]
    pub fn changes(&self) -> Option<&Entity<Changes>> {
        self.changes.as_ref()
    }

    /// Whether there is a folder whose changes can be shown.
    #[must_use]
    pub fn offers_changes(&self) -> bool {
        let workspace = self.data.workspace.as_ref();
        self.changes.is_some() && workspace.is_some_and(|it| !it.missing)
    }

    /// What git says of that folder, once it is known.
    #[must_use]
    pub fn git_status<'a>(&self, cx: &'a App) -> Option<&'a Status> {
        self.changes.as_ref()?.read(cx).status().ready()
    }

    /// The tools work over another folder.
    pub(crate) fn show_changes(&mut self, cx: &mut Context<Self>) {
        let cwd = self.data.cwd().filter(|_| self.offers_changes());
        if let Some(changes) = &self.changes {
            changes.update(cx, |changes, cx| changes.show(cwd, cx));
        }
    }

    /// The patch of the selected tab. `None` for a tab of another kind.
    #[must_use]
    pub fn active_diff<'a>(&self, cx: &'a App) -> Option<&'a Shown> {
        let open = self.diffs.get(self.data.active_tab()?)?;
        Some(open.diff.read(cx).patch())
    }

    /// The path of the file in the selected edit of Claude, when it can be opened as it is now.
    #[must_use]
    pub fn file_of_edit<'a>(&self, cx: &'a App) -> Option<&'a str> {
        let tab = self.data.active_tab()?;
        let file = self.active_diff(cx)?.ready()?.files.first()?;
        matches!(tab.kind, TabKind::Edit(_)).then_some(&file.path)
    }

    /// Whether that file differs from the last commit. It is known only of the folder the tools work over.
    #[must_use]
    pub fn is_edited_file_changed(&self, cx: &App) -> bool {
        let Some(path) = self.file_of_edit(cx) else {
            return false;
        };
        let changes = self.git_status(cx).into_iter().flat_map(|it| &it.changes);
        self.data.active_tab().map(|it| &it.cwd) == self.data.cwd().as_ref()
            && changes.into_iter().any(|it| it.path == path)
    }

    /// For the journal of problems.
    pub(crate) fn changes_snapshot(&self, cx: &App) -> serde_json::Value {
        let changes = self.changes.as_ref().map(|it| it.read(cx).snapshot());
        let diff = self.active_diff(cx).map(loadable::Loadable::status);
        serde_json::json!({ "changes": changes, "diff": diff })
    }

    // Diffs

    /// Opens the changes of a file from the last commit in a tab.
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
        let (cwd, path) = self.place_of_file(cwd, &edit.path, cx);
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
        if !self.is_edited_file_changed(cx) {
            return;
        }
        if let Some(path) = self.file_of_edit(cx).map(str::to_string) {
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

    /// Reads the diff of the tab again, or for the first time.
    pub(crate) fn load_diff(&mut self, tab: &EditorTab, cx: &mut Context<Self>) {
        if !self.diffs.contains_key(tab) {
            let Some(diff) = self.new_diff(tab, cx) else {
                return;
            };
            let watches = [
                cx.observe(&diff, |this, diff, cx| {
                    let patch = diff.read(cx).patch().ready().cloned();
                    let files = patch.iter().flat_map(|it| &it.files);
                    for file in files {
                        this.need_grammar(Language::of_path(&file.path), cx);
                    }
                    this.changed(cx);
                }),
                cx.subscribe(&diff, |this, _, error: &git::Error, cx| {
                    this.report("Cannot load: diff", error, cx);
                }),
            ];
            let open = OpenDiff {
                diff,
                _watches: watches,
            };
            self.diffs.insert(tab.clone(), open);
        }
        if let Some(open) = self.diffs.get(tab) {
            open.diff.clone().update(cx, Diff::look);
        }
    }

    fn new_diff(
        &self,
        tab: &EditorTab,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Diff>> {
        if let TabKind::Edit(number) = tab.kind {
            // An edit of Claude is in the conversation, git is not asked.
            let edit = self.data.edits.get(&number).cloned()?;
            let threads = self.read_threads(cx)?.conversations();
            let tab = tab.clone();
            let of = format!("{} {}, an edit", tab.cwd.display(), tab.path);
            let diff = Diff::from(&of, move || {
                let patch = threads.patch(&tab.cwd, &tab.path, &edit);
                patch.map_err(|error| match error {
                    transcript::Error::NoTexts => {
                        git::Error::refused(error.to_string())
                    }
                    transcript::Error::NotCompared(_) => {
                        git::Error::failed(error.to_string(), error)
                    }
                })
            });
            return Some(cx.new(|_| diff));
        }
        let path = (tab.path != EditorTab::ALL).then_some(tab.path.as_str());
        let changes = self.changes.as_ref()?;
        Some(changes.update(cx, |it, cx| it.diff(&tab.cwd, path, cx)))
    }

    /// The texts of the folder can be others, so the diff and the marks in sight are looked at again.
    pub(crate) fn patches_changed(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.data.active_tab().cloned() else {
            return;
        };
        match tab.kind {
            TabKind::Diff | TabKind::Edit(_) => self.load_diff(&tab, cx),
            TabKind::File => self.look_at_changes(cx),
            TabKind::Workflow(_) => {}
        }
    }

    /// The editor in sight compares its text with the last commit.
    pub(crate) fn look_at_changes(&mut self, cx: &mut Context<Self>) {
        if let Some((_, document)) = self.active_document(cx) {
            document.update(cx, document::Document::look_at_changes);
        }
    }

    /// After a commit or a discarded change there is nothing to compare, so the diff is closed. That
    /// of a text that is not saved stays: git does not list it.
    pub(crate) fn close_stale_diffs(&mut self, cx: &mut Context<Self>) {
        let (Some(cwd), Some(git)) = (self.data.cwd(), self.git_status(cx)) else {
            return;
        };
        let is_stale = |tab: &EditorTab| {
            let of_file = EditorTab {
                kind: TabKind::File,
                ..tab.clone()
            };
            let file = self.file_of(&of_file, cx);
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
        let (data, diffs) = (&mut self.data, &mut self.diffs);
        data.tabs.retain(|tab| {
            let is_kept = is_stale.next() != Some(true);
            if !is_kept {
                diffs.remove(tab);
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
                self.after_tabs_changed(self.data.tabs.len().saturating_sub(1), cx);
            }
        }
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
            self.nothing_selected(cx);
            return;
        };
        let git = self.changes.as_ref();
        let is_committing = git.is_some_and(|it| it.read(cx).is_committing());
        if changes.is_empty() || is_committing {
            return;
        }
        let unsaved = changes.iter().filter(|change| {
            let tab = EditorTab {
                cwd: cwd.clone(),
                path: change.path.clone(),
                kind: TabKind::File,
            };
            let file = self.file_of(&tab, cx);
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
        if let Some(git) = &self.changes {
            git.update(cx, |git, cx| git.throw_away(cwd, &changes, cx));
        }
    }
}
