//! What a document cannot do by itself: a jump to another file, and the edits of more files that a
//! language server wants, by a rename or by an action.
//!
//! ```text
//! the server is asked ─▶ are all the files open? ── yes ─▶ can all be edited? ── yes ─▶ all are
//!        ▲                        │ no                              │ no
//!        └── they are opened ◀────┘                                 └─▶ nothing is changed
//! ```
//!
//! No edit is written to the disk. The files stay open and unsaved, so each can be looked at, undone
//! and saved. The server is asked again once it has the text of all the files from the window: what it
//! has said before could be of another text of a file on the disk.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use document::{Document, RenameEnd, Wish};
use domain::{ActionSteps, CopyError, FilesEdit, ServerItem, Utf16Position};
use futures::channel::oneshot;
use gpui_kit::{AppContext, AsyncApp, Context, Entity, Task, WeakEntity};

use crate::data::{EditorTab, FilePlace, Loadable, Location, Reveal, TabKind};
use crate::{AppState, NoticeLevel, update};

/// The open documents of a folder with the numbers of their texts.
type Texts = HashMap<EditorTab, u64>;

/// The command of a language server that the user has chosen and that runs. Only meanwhile the
/// servers may edit files.
pub(crate) struct Command {
    cwd: PathBuf,
    /// As they were when it began.
    texts: Texts,
}

/// What was edited.
struct Edited {
    files: usize,
    opened: usize,
}

/// How far an edit has got.
enum Step {
    Done(usize),
    /// These have to be open first.
    Open(Vec<EditorTab>),
}

/// How many times the server may name files that are not open yet.
const ROUNDS: usize = 4;

impl AppState {
    pub(crate) fn on_wish(
        &mut self,
        tab: &EditorTab,
        document: &Entity<Document>,
        wish: &Wish,
        cx: &mut Context<Self>,
    ) {
        match wish {
            Wish::Show { path, at } => self.show_place(tab, path, *at, cx),
            Wish::Choose(found) => {
                let title = "Definitions".to_string();
                self.show_places(tab, title, found.clone(), cx);
            }
            Wish::Rename { at, new_name, end } => {
                self.rename(tab, document, *at, new_name.clone(), end.clone(), cx);
            }
            Wish::Act { action, revision } => {
                self.act(tab, document, action.clone(), *revision, cx);
            }
            Wish::NoActions => {
                let message =
                    "The language server has nothing to offer at the caret.";
                self.show(
                    NoticeLevel::Warning,
                    "No code actions",
                    message.into(),
                    cx,
                );
            }
        }
    }

    // The jump

    /// Shows a place that a file of the tab `from` leads to. The arrow back returns.
    fn show_place(
        &mut self,
        from: &EditorTab,
        path: &str,
        at: Utf16Position,
        cx: &mut Context<Self>,
    ) {
        self.note("go to definition", path);
        let tab = EditorTab {
            cwd: from.cwd.clone(),
            path: path.to_string(),
            kind: TabKind::File,
        };
        self.jump(tab, Reveal::Server(at), cx);
    }

    /// Shows a place of a file and keeps the one of now, so that the arrow back returns to it.
    pub(crate) fn jump(
        &mut self,
        tab: EditorTab,
        to: Reveal,
        cx: &mut Context<Self>,
    ) {
        let here = self.place_now(cx);
        self.keep_place(here);
        self.show_file(tab, Some(to), cx);
    }

    /// Where the user is, with the caret in the open file.
    pub(crate) fn place_now(&self, cx: &Context<Self>) -> Location {
        let file = self.active_document().map(|(tab, document)| {
            let (line, column) = document.read(cx).caret(cx).unwrap_or((1, 1));
            FilePlace { tab, line, column }
        });
        Location {
            file,
            ..self.data.location.clone()
        }
    }

    // Edits of more files

    fn rename(
        &mut self,
        tab: &EditorTab,
        document: &Entity<Document>,
        at: Utf16Position,
        new_name: String,
        end: RenameEnd,
        cx: &mut Context<Self>,
    ) {
        self.note("rename a symbol", &tab.path);
        let cwd = tab.cwd.clone();
        let revision = document.read(cx).revision();
        let document = document.downgrade();
        cx.spawn(async move |this, cx| {
            let ask = async |cx: &mut AsyncApp| {
                let asked = document.update(cx, |document, cx| {
                    let is_same = document.revision() == revision;
                    is_same.then(|| document.ask_rename(at, &new_name, cx))
                });
                answered(asked).await
            };
            let edited = edit_files(&this, &cwd, ask, None, cx).await;
            if let Ok(edited) = &edited {
                update(&this, cx, |this, cx| {
                    this.tell_edited("Renamed", edited, cx);
                });
            }
            end.tell(edited.map(|_| ()));
        })
        .detach();
    }

    fn act(
        &mut self,
        tab: &EditorTab,
        document: &Entity<Document>,
        action: ServerItem,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        self.note("code action", &tab.path);
        let cwd = tab.cwd.clone();
        let document = document.downgrade();
        cx.spawn(async move |this, cx| {
            let end = act(&this, &document, &cwd, &action, revision, cx).await;
            update(&this, cx, |this, cx| match end {
                Ok(edited) => this.tell_edited("Edited", &edited, cx),
                Err(why) => {
                    let title = "The action was not done";
                    this.show(NoticeLevel::Warning, title, why, cx);
                }
            });
        })
        .detach();
    }

    /// A server edits files as a part of the command that runs.
    pub(crate) fn on_edit_asked(
        &mut self,
        cwd: PathBuf,
        id: u64,
        edit: FilesEdit,
        cx: &mut Context<Self>,
    ) {
        let command = self.command.as_ref().filter(|it| it.cwd == cwd);
        let texts = command.map(|it| it.texts.clone());
        let backend = self.backend();
        cx.spawn(async move |this, cx| {
            let end = match texts {
                Some(texts) => {
                    let ask = async |_: &mut AsyncApp| Ok(edit.clone());
                    edit_files(&this, &cwd, ask, Some(texts), cx).await
                }
                None => Err("the user has not asked for it".to_string()),
            };
            update(&this, cx, |this, cx| match &end {
                Ok(edited) => this.tell_edited("Edited", edited, cx),
                Err(why) => {
                    tracing::warn!(why, "an edit of a language server is refused");
                }
            });
            let answer = cx.background_spawn(async move {
                backend.answer_edit(&cwd, id, end.err())
            });
            if let Err(error) = answer.await {
                tracing::warn!(%error, "a language server waits for its edit");
            }
        })
        .detach();
    }

    /// Of an edit that is all in sight nothing is told.
    fn tell_edited(&mut self, what: &str, edited: &Edited, cx: &mut Context<Self>) {
        let Edited { files, opened } = edited;
        if *files < 2 && *opened == 0 {
            return;
        }
        let opened = match opened {
            0 => String::new(),
            1 => " One of them was opened for it.".to_string(),
            opened => format!(" {opened} of them were opened for it."),
        };
        let title = match files {
            1 => format!("{what} in one file"),
            files => format!("{what} in {files} files"),
        };
        let message = format!("Nothing is saved yet.{opened}");
        self.show(NoticeLevel::Success, &title, message, cx);
    }

    fn texts(&self, cwd: &Path, cx: &Context<Self>) -> Texts {
        let files = self.data.files.iter().filter(|(tab, _)| tab.cwd == cwd);
        let texts = files.filter_map(|(tab, file)| {
            let document = file.document.ready()?;
            Some((tab.clone(), document.read(cx).revision()))
        });
        texts.collect()
    }

    /// Edits all the files or none. `texts` are those that the server was asked about.
    fn edit_open_files(
        &mut self,
        cwd: &Path,
        edit: &FilesEdit,
        texts: &Texts,
        cx: &mut Context<Self>,
    ) -> Result<Step, String> {
        if edit.has_file_operations {
            return Err("It would also create, rename or delete files, which \
                Aigent cannot do yet. Nothing was changed."
                .to_string());
        }
        let tabs = edit.files.iter().map(|file| EditorTab {
            cwd: cwd.to_path_buf(),
            path: file.path.clone(),
            kind: TabKind::File,
        });
        let tabs: Vec<_> = tabs.collect();
        let is_missing = |tab: &&EditorTab| !texts.contains_key(*tab);
        let missing: Vec<_> = tabs.iter().filter(is_missing).cloned().collect();
        if !missing.is_empty() {
            return Ok(Step::Open(missing));
        }
        let mut plans = Vec::with_capacity(tabs.len());
        for (tab, file) in tabs.iter().zip(&edit.files) {
            let refused = |why: String| {
                format!("{} cannot be edited: {why}. Nothing was changed.", tab.path)
            };
            let document = self.document(tab.cwd.clone(), tab.path.clone());
            let document =
                document.ok_or_else(|| refused("it was closed".to_string()))?;
            let asked = texts.get(tab).copied();
            let plan = document.read(cx).plan(file, asked, cx).map_err(refused)?;
            plans.push((document, plan));
        }
        for (document, plan) in &plans {
            document.update(cx, |document, cx| document.change(plan, cx));
        }
        Ok(Step::Done(plans.len()))
    }

    /// Opens the files as tabs behind the selected one. Each end comes once the file is there or
    /// could not be read.
    fn open_behind(
        &mut self,
        tabs: &[EditorTab],
        cx: &mut Context<Self>,
    ) -> Vec<oneshot::Receiver<()>> {
        let ends = tabs.iter().map(|tab| {
            if !self.data.tabs.contains(tab) {
                self.data.tabs.push(tab.clone());
            }
            let file = self.data.files.get(tab).map(|it| &it.document);
            if !matches!(file, Some(Loadable::Loading)) {
                self.open_document(tab.clone(), cx);
            }
            let (sender, end) = oneshot::channel();
            if let Some(file) = self.data.files.get_mut(tab) {
                match &file.document {
                    Loadable::Loading => file.waiting.push(sender),
                    // It is there already, and who waits has only to look.
                    _ => drop(sender),
                }
            }
            end
        });
        ends.collect()
    }
}

/// The answer that a document was asked for, `None` when its text has changed before.
async fn answered<T: 'static>(
    asked: gpui_kit::Result<Option<Task<Result<T, CopyError>>>>,
) -> Result<T, String> {
    let changed = || "The text has changed meanwhile, try it again.".to_string();
    let closed = |_| "The file was closed meanwhile.".to_string();
    let asked = asked.map_err(closed)?.ok_or_else(changed)?;
    asked.await.map_err(|error| match error {
        CopyError::Failed(error) => error.message,
        CopyError::OutOfStep => changed(),
        CopyError::Ended => {
            "The language server is not there now, try it again.".to_string()
        }
    })
}

/// Does the edit that `ask` gives, all of it or nothing. `texts` are those it is about when it does
/// not say it, or those of the time when it is asked for.
async fn edit_files(
    state: &WeakEntity<AppState>,
    cwd: &Path,
    ask: impl AsyncFn(&mut AsyncApp) -> Result<FilesEdit, String>,
    texts: Option<Texts>,
    cx: &mut AsyncApp,
) -> Result<Edited, String> {
    let mut opened = Vec::new();
    let end = edit_in_rounds(state, cwd, ask, texts, &mut opened, cx).await;
    match end {
        Ok(files) => Ok(Edited {
            files,
            opened: opened.len(),
        }),
        Err(why) => {
            // What was opened for nothing goes away, unless the user has written to it since.
            update(state, cx, |state, cx| {
                for tab in &opened {
                    let file = state.data.files.get(tab);
                    if file.is_none_or(|it| !it.state.is_only_here) {
                        state.remove_tab(tab, cx);
                    }
                }
            });
            Err(why)
        }
    }
}

async fn edit_in_rounds(
    state: &WeakEntity<AppState>,
    cwd: &Path,
    ask: impl AsyncFn(&mut AsyncApp) -> Result<FilesEdit, String>,
    texts: Option<Texts>,
    opened: &mut Vec<EditorTab>,
    cx: &mut AsyncApp,
) -> Result<usize, String> {
    let closed = |_| "The window was closed.".to_string();
    for _ in 0..ROUNDS {
        let mut now = state
            .update(cx, |state, cx| state.texts(cwd, cx))
            .map_err(closed)?;
        now.extend(texts.clone().unwrap_or_default());
        let edit = ask(cx).await?;
        let step = state
            .update(cx, |state, cx| state.edit_open_files(cwd, &edit, &now, cx))
            .map_err(closed)??;
        let missing = match step {
            Step::Done(files) => return Ok(files),
            Step::Open(missing) => missing,
        };
        let (new, ends) = state
            .update(cx, |state, cx| {
                let is_new = |tab: &&EditorTab| !state.data.tabs.contains(*tab);
                let new: Vec<_> = missing.iter().filter(is_new).cloned().collect();
                (new, state.open_behind(&missing, cx))
            })
            .map_err(closed)?;
        opened.extend(new);
        for (tab, end) in missing.iter().zip(ends) {
            // Dropped or told, what counts is whether the document is there.
            if end.await.is_err() {
                tracing::trace!("a file was open already, or was closed");
            }
            let is_open = state.read_with(cx, |state, _| {
                let file = state.data.files.get(tab);
                file.is_some_and(|it| it.document.ready().is_some())
            });
            if !is_open.map_err(closed)? {
                return Err(format!(
                    "{} cannot be opened. Nothing was changed.",
                    tab.path
                ));
            }
        }
    }
    Err(
        "The language server names other files each time. Nothing was changed."
            .to_string(),
    )
}

/// Does an action: its edit first and then its command, as the protocol says.
async fn act(
    state: &WeakEntity<AppState>,
    document: &WeakEntity<Document>,
    cwd: &Path,
    action: &ServerItem,
    revision: u64,
    cx: &mut AsyncApp,
) -> Result<Edited, String> {
    let steps: Rc<RefCell<ActionSteps>> = Rc::default();
    let ask = async |cx: &mut AsyncApp| {
        let asked = document.update(cx, |document, cx| {
            let is_same = document.revision() == revision;
            is_same
                .then(|| document.ask("action", |it| it.resolve_action(action), cx))
        });
        let mut answer = answered(asked).await?;
        let edit = answer.edit.take().unwrap_or_default();
        steps.replace(answer);
        Ok(edit)
    };
    let edited = edit_files(state, cwd, ask, None, cx).await?;
    let Some(command) = steps.take().command else {
        return Ok(edited);
    };
    let closed = |_| "The window was closed.".to_string();
    state
        .update(cx, |state, cx| {
            let texts = state.texts(cwd, cx);
            let cwd = cwd.to_path_buf();
            state.command = Some(Command { cwd, texts });
        })
        .map_err(closed)?;
    let asked = document.update(cx, |document, cx| {
        Some(document.ask("command", |it| it.run_command(&command), cx))
    });
    let end = answered(asked).await;
    update(state, cx, |state, _| state.command = None);
    end.map(|()| edited)
}
