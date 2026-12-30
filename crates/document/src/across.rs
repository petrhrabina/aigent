//! The edits of more files that a language server wants, by a rename or by an action.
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
use std::path::{Path, PathBuf};
use std::rc::Rc;

use diagnostics::note;
use gpui_kit::{AsyncApp, Context, Entity, Task, WeakEntity};
use loadable::Loadable;
use lsp::{ActionSteps, FilesEdit, ServerItem, Utf16Position};

use crate::documents::{Command, Texts, update};
use crate::{Document, Documents, Event, FileId, RenameEnd, Wish};

/// What was edited.
struct Edited {
    files: usize,
    opened: usize,
}

/// How far an edit has got.
enum Step {
    Done(usize),
    /// These have to be open first.
    Open(Vec<FileId>),
}

/// How many times the server may name files that are not open yet.
const ROUNDS: usize = 4;

impl Documents {
    pub(crate) fn on_wish(
        file: &FileId,
        document: &Entity<Document>,
        wish: &Wish,
        cx: &mut Context<Self>,
    ) {
        let from = file.clone();
        match wish {
            Wish::Show { path, at } => {
                let (path, at) = (path.clone(), *at);
                cx.emit(Event::Show { from, path, at });
            }
            Wish::Choose(found) => {
                let found = found.clone();
                cx.emit(Event::Choose { from, found });
            }
            Wish::Rename { at, new_name, end } => {
                Self::rename(file, document, *at, new_name.clone(), end.clone(), cx);
            }
            Wish::Act { action, revision } => {
                Self::act(file, document, action.clone(), *revision, cx);
            }
            Wish::NoActions => cx.emit(Event::NoActions),
        }
    }

    fn rename(
        file: &FileId,
        document: &Entity<Document>,
        at: Utf16Position,
        new_name: String,
        end: RenameEnd,
        cx: &mut Context<Self>,
    ) {
        note("rename a symbol", &file.path);
        let cwd = file.cwd.clone();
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
                update(&this, cx, |_, cx| {
                    Self::tell_edited("Renamed", edited, cx);
                });
            }
            end.tell(edited.map(|_| ()));
        })
        .detach();
    }

    fn act(
        file: &FileId,
        document: &Entity<Document>,
        action: ServerItem,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        note("code action", &file.path);
        let cwd = file.cwd.clone();
        let document = document.downgrade();
        cx.spawn(async move |this, cx| {
            let end = act(&this, &document, &cwd, &action, revision, cx).await;
            update(&this, cx, |_, cx| match end {
                Ok(edited) => Self::tell_edited("Edited", &edited, cx),
                Err(why) => cx.emit(Event::NotActed(why)),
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
        cx.spawn(async move |this, cx| {
            let end = match texts {
                Some(texts) => {
                    let ask = async |_: &mut AsyncApp| Ok(edit.clone());
                    edit_files(&this, &cwd, ask, Some(texts), cx).await
                }
                None => Err("the user has not asked for it".to_string()),
            };
            update(&this, cx, |this, cx| {
                match &end {
                    Ok(edited) => Self::tell_edited("Edited", edited, cx),
                    Err(why) => {
                        tracing::warn!(
                            why,
                            "an edit of a language server is refused"
                        );
                    }
                }
                if let Some(servers) = &this.servers {
                    servers.read(cx).answer_edit(&cwd, id, end.err());
                }
            });
        })
        .detach();
    }

    /// Of an edit that is all in sight nothing is told.
    fn tell_edited(what: &'static str, edited: &Edited, cx: &mut Context<Self>) {
        let Edited { files, opened } = *edited;
        if files >= 2 || opened > 0 {
            cx.emit(Event::Edited {
                what,
                files,
                opened,
            });
        }
    }

    fn texts(&self, cwd: &Path, cx: &Context<Self>) -> Texts {
        let files = self.files().filter(|(id, _)| id.cwd == cwd);
        let texts = files.filter_map(|(id, file)| {
            let document = file.document.ready()?;
            Some((id.clone(), document.read(cx).revision()))
        });
        texts.collect()
    }

    /// Edits all the files or none. `texts` are those that the server was asked about.
    fn edit_open_files(
        &self,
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
        let ids = edit.files.iter().map(|file| FileId {
            cwd: cwd.to_path_buf(),
            path: file.path.clone(),
        });
        let ids: Vec<_> = ids.collect();
        let is_missing = |id: &&FileId| !texts.contains_key(*id);
        let missing: Vec<_> = ids.iter().filter(is_missing).cloned().collect();
        if !missing.is_empty() {
            return Ok(Step::Open(missing));
        }
        let mut plans = Vec::with_capacity(ids.len());
        for (id, file) in ids.iter().zip(&edit.files) {
            let refused = |why: String| {
                format!("{} cannot be edited: {why}. Nothing was changed.", id.path)
            };
            let document = self.document(id);
            let document =
                document.ok_or_else(|| refused("it was closed".to_string()))?;
            let asked = texts.get(id).copied();
            let plan = document.read(cx).plan(file, asked, cx).map_err(refused)?;
            plans.push((document, plan));
        }
        for (document, plan) in &plans {
            document.update(cx, |document, cx| document.change(plan, cx));
        }
        Ok(Step::Done(plans.len()))
    }

    /// Opens those of the files that are not open. Returns them.
    fn open_behind(
        &mut self,
        files: &[FileId],
        cx: &mut Context<Self>,
    ) -> Vec<FileId> {
        let is_new = |id: &&FileId| self.file(id).is_none();
        let new: Vec<_> = files.iter().filter(is_new).cloned().collect();
        for id in files {
            // One that could not be read is tried again.
            let is_loading = self
                .file(id)
                .is_some_and(|it| matches!(it.document, Loadable::Loading));
            if !is_loading {
                self.open(id.clone(), cx);
            }
        }
        for id in &new {
            cx.emit(Event::OpenedBehind(id.clone()));
        }
        new
    }
}

/// The answer that a document was asked for, `None` when its text has changed before.
async fn answered<T: 'static>(
    asked: gpui_kit::Result<Option<Task<Result<T, lsp::Error>>>>,
) -> Result<T, String> {
    let changed = || "The text has changed meanwhile, try it again.".to_string();
    let closed = |_| "The file was closed meanwhile.".to_string();
    let asked = asked.map_err(closed)?.ok_or_else(changed)?;
    asked.await.map_err(|error| match error {
        lsp::Error::OutOfStep => changed(),
        lsp::Error::Ended => {
            "The language server is not there now, try it again.".to_string()
        }
        error => error.to_string(),
    })
}

/// Does the edit that `ask` gives, all of it or nothing. `texts` are those it is about when it does
/// not say it, or those of the time when it is asked for.
async fn edit_files(
    documents: &WeakEntity<Documents>,
    cwd: &Path,
    ask: impl AsyncFn(&mut AsyncApp) -> Result<FilesEdit, String>,
    texts: Option<Texts>,
    cx: &mut AsyncApp,
) -> Result<Edited, String> {
    let mut opened = Vec::new();
    let end = edit_in_rounds(documents, cwd, ask, texts, &mut opened, cx).await;
    match end {
        Ok(files) => Ok(Edited {
            files,
            opened: opened.len(),
        }),
        Err(why) => {
            // What was opened for nothing goes away, unless the user has written to it since.
            update(documents, cx, |it, cx| {
                for id in opened {
                    let file = it.file(&id);
                    if file.is_none_or(|it| !it.state.is_only_here) {
                        it.close(&id, cx);
                        cx.emit(Event::GivenUp(id));
                    }
                }
            });
            Err(why)
        }
    }
}

async fn edit_in_rounds(
    documents: &WeakEntity<Documents>,
    cwd: &Path,
    ask: impl AsyncFn(&mut AsyncApp) -> Result<FilesEdit, String>,
    texts: Option<Texts>,
    opened: &mut Vec<FileId>,
    cx: &mut AsyncApp,
) -> Result<usize, String> {
    let closed = |_| "The window was closed.".to_string();
    for _ in 0..ROUNDS {
        let mut now = documents
            .update(cx, |it, cx| it.texts(cwd, cx))
            .map_err(closed)?;
        now.extend(texts.clone().unwrap_or_default());
        let edit = ask(cx).await?;
        let step = documents
            .update(cx, |it, cx| it.edit_open_files(cwd, &edit, &now, cx))
            .map_err(closed)??;
        let missing = match step {
            Step::Done(files) => return Ok(files),
            Step::Open(missing) => missing,
        };
        let (new, ends) = documents
            .update(cx, |it, cx| {
                let new = it.open_behind(&missing, cx);
                let ends = missing.iter().map(|id| it.when_opened(id));
                (new, ends.collect::<Vec<_>>())
            })
            .map_err(closed)?;
        opened.extend(new);
        for (id, end) in missing.iter().zip(ends) {
            // Dropped or told, what counts is whether the document is there.
            if end.await.is_err() {
                tracing::trace!("a file was open already, or was closed");
            }
            let is_open = documents.read_with(cx, |it, _| it.document(id).is_some());
            if !is_open.map_err(closed)? {
                return Err(format!(
                    "{} cannot be opened. Nothing was changed.",
                    id.path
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
    documents: &WeakEntity<Documents>,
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
    let edited = edit_files(documents, cwd, ask, None, cx).await?;
    let Some(command) = steps.take().command else {
        return Ok(edited);
    };
    let closed = |_| "The window was closed.".to_string();
    documents
        .update(cx, |it, cx| {
            let texts = it.texts(cwd, cx);
            let cwd = cwd.to_path_buf();
            it.command = Some(Command { cwd, texts });
        })
        .map_err(closed)?;
    let asked = document.update(cx, |document, cx| {
        Some(document.ask("command", |it| it.run_command(&command), cx))
    });
    let end = answered(asked).await;
    update(documents, cx, |it, _| it.command = None);
    end.map(|()| edited)
}
