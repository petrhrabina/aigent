//! The open files of the window: a document for each, its save, and the colours of its language.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use diagnostics::Call;
use futures::StreamExt;
use futures::channel::oneshot;
use futures::future::join_all;
use gpui_kit::{
    AppContext, AsyncApp, Context, Entity, EventEmitter, Subscription, Task,
    WeakEntity,
};
use language::Language;
use loadable::Loadable;
use lsp::{Definition, Servers, Utf16Position};

use crate::languages::add_grammars;
use crate::{
    Copies, Document, DocumentState, Error, FileId, News, NotSaved, SaveDue, Wish,
    has_grammar,
};

/// An open file. It is open until [`Documents::close`], whatever is in sight.
pub struct OpenFile {
    /// Its document, once it was read.
    pub document: Loadable<Entity<Document>, Error>,
    /// That of the document, so that who draws it need not ask the document.
    pub state: DocumentState,
    /// The load, and then the watch of the document. Both end with the file.
    #[expect(dead_code, reason = "its drop ends the load")]
    opening: Option<Task<()>>,
    watch: Option<[Subscription; 3]>,
    /// Those who wait for the end of the load.
    waiting: Vec<oneshot::Sender<()>>,
}

/// What of the open files somebody else has to do something with.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The file could not be read.
    NotOpened(Error),
    /// The text is not on the disk. What the user can do is in [`DocumentState::trouble`].
    NotSaved {
        /// The file.
        file: FileId,
        /// Why.
        error: NotSaved,
    },
    /// Some languages have no colours, told once.
    NoColours(Error),
    /// The user goes to a place that a file leads to.
    Show {
        /// Where the user comes from.
        from: FileId,
        /// The path of the other one, as in [`Definition::path`].
        path: String,
        /// The place there.
        at: Utf16Position,
    },
    /// The user is to choose one of the places where a name is defined.
    Choose {
        /// The file with the name.
        from: FileId,
        /// The places.
        found: Vec<Definition>,
    },
    /// The user has asked for the actions at the caret, and there are none.
    NoActions,
    /// More files were edited, or some that the user does not see. Nothing is saved yet.
    Edited {
        /// In the past tense, such as `Renamed`.
        what: &'static str,
        /// How many files.
        files: usize,
        /// How many of them were opened for it.
        opened: usize,
    },
    /// An action of a language server was not done, and why.
    NotActed(String),
    /// The file was opened to be edited, not to be looked at.
    OpenedBehind(FileId),
    /// It was closed again, as nothing came of the edit.
    GivenUp(FileId),
}

/// Open files with the numbers of their texts.
pub(crate) type Texts = HashMap<FileId, u64>;

/// The command of a language server that the user has chosen and that runs. Only meanwhile the servers may
/// edit files.
pub(crate) struct Command {
    pub cwd: PathBuf,
    /// As they were when it began.
    pub texts: Texts,
}

/// All open files. That one of them is another is a `notify`.
pub struct Documents {
    pub(crate) copies: Arc<dyn Copies>,
    pub(crate) servers: Option<Entity<Servers>>,
    files: HashMap<FileId, OpenFile>,
    /// The grammars on their way, by the name in the kit.
    grammars: HashMap<&'static str, Task<()>>,
    /// Why there are no colours, as far as the user has been told.
    told: HashSet<String>,
    autosave: Option<Duration>,
    /// The command of a language server that runs.
    pub(crate) command: Option<Command>,
}

impl EventEmitter<Event> for Documents {}

impl Documents {
    /// No file is open yet. What the `servers` say of an open one, its document gets.
    pub fn new(
        copies: Arc<dyn Copies>,
        servers: Option<Entity<Servers>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut news = copies.news();
        cx.spawn(async move |this, cx| {
            while let Some(news) = news.next().await {
                if !update(&this, cx, |this, cx| this.hear(&news, cx)) {
                    break;
                }
            }
        })
        .detach();
        if let Some(servers) = &servers {
            cx.subscribe(servers, |this, _, event, cx| {
                this.hear_servers(event, cx);
            })
            .detach();
        }
        Self {
            copies,
            servers,
            files: HashMap::new(),
            grammars: HashMap::new(),
            told: HashSet::new(),
            autosave: None,
            command: None,
        }
    }

    fn hear(&mut self, news: &News, cx: &mut Context<Self>) {
        let (News::OutOfStep(file) | News::FileChanged(file)) = news;
        let Some(document) = self.document(file) else {
            return;
        };
        document.update(cx, |document, cx| match news {
            News::OutOfStep(_) => document.resend(cx),
            News::FileChanged(_) => document.read_disk(cx),
        });
    }

    fn hear_servers(&mut self, event: &lsp::Event, cx: &mut Context<Self>) {
        match event {
            lsp::Event::Diagnostics(told) => {
                let file = FileId {
                    cwd: told.cwd.clone(),
                    path: told.path.clone(),
                };
                if let Some(document) = self.document(&file) {
                    document.update(cx, |it, cx| it.take_diagnostics(told, cx));
                }
            }
            lsp::Event::Changed(cwd) => {
                for document in self.documents_in(cwd) {
                    document.update(cx, Document::look_for_servers);
                }
            }
            lsp::Event::KnowMore(cwd) => {
                for document in self.documents_in(cwd) {
                    document.update(cx, Document::servers_know_more);
                }
            }
            lsp::Event::EditAsked { cwd, id, edit } => {
                self.on_edit_asked(cwd.clone(), *id, edit.clone(), cx);
            }
            // The user is told of it, which is not up to the documents.
            lsp::Event::Failed { .. } => {}
        }
    }

    // What is open

    /// The file, `None` when it is not open.
    #[must_use]
    pub fn file(&self, file: &FileId) -> Option<&OpenFile> {
        self.files.get(file)
    }

    /// All open files, in no order.
    pub fn files(&self) -> impl Iterator<Item = (&FileId, &OpenFile)> {
        self.files.iter()
    }

    /// The document of an open file, once it was read.
    #[must_use]
    pub fn document(&self, file: &FileId) -> Option<Entity<Document>> {
        self.files.get(file)?.document.ready().cloned()
    }

    fn documents_in(&self, cwd: &Path) -> Vec<Entity<Document>> {
        let files = self.files.iter().filter(|(file, _)| file.cwd == cwd);
        files
            .filter_map(|(_, file)| file.document.ready().cloned())
            .collect()
    }

    /// Opens the file, unless it is open. An open one is never read anew, or what the user has written
    /// would be gone.
    pub fn open(&mut self, id: FileId, cx: &mut Context<Self>) {
        let file = self.files.get(&id);
        if file.is_some_and(|it| it.document.ready().is_some()) {
            return;
        }
        let copies = self.copies.clone();
        let opening = cx.spawn({
            let id = id.clone();
            async move |this, cx| {
                let file = id.clone();
                let opened = cx.background_spawn(async move {
                    let params = format!("{} {}", file.cwd.display(), file.path);
                    Call::new("document", "open", &params)
                        .observe(|| copies.open(&file.cwd, &file.path))
                });
                let opened = opened.await;
                update(&this, cx, |this, cx| {
                    let document = opened.map(|opened| {
                        let copies = this.copies.clone();
                        let FileId { cwd, path } = id.clone();
                        cx.new(|_| Document::new(copies, cwd, path, opened))
                    });
                    this.opened(&id, document, cx);
                    cx.notify();
                });
            }
        });
        let file = OpenFile {
            document: Loadable::Loading,
            state: DocumentState::default(),
            opening: Some(opening),
            watch: None,
            waiting: Vec::new(),
        };
        self.files.insert(id, file);
        cx.notify();
    }

    fn opened(
        &mut self,
        id: &FileId,
        document: Result<Entity<Document>, Error>,
        cx: &mut Context<Self>,
    ) {
        let document = match document {
            Ok(document) => Loadable::Ready(document),
            Err(error) => {
                cx.emit(Event::NotOpened(error.clone()));
                Loadable::Failed(error)
            }
        };
        let watch = document.ready().map(|document| {
            self.begin(id, document, cx);
            Self::watch(id, document, cx)
        });
        // It can only be there: closing it ends the load.
        if let Some(file) = self.files.get_mut(id) {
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

    /// Gives a new document what is known already.
    fn begin(
        &mut self,
        id: &FileId,
        document: &Entity<Document>,
        cx: &mut Context<Self>,
    ) {
        let servers = self.servers.as_ref();
        let known =
            servers.map_or_default(|it| it.read(cx).of_file(&id.cwd, &id.path));
        document.update(cx, |document, cx| {
            for told in &known {
                document.take_diagnostics(told, cx);
            }
            document.set_autosave(self.autosave, cx);
        });
        let document = document.read(cx);
        if document.state().too_large.is_none() {
            self.need_grammar(document.language(), cx);
        }
    }

    fn watch(
        id: &FileId,
        document: &Entity<Document>,
        cx: &mut Context<Self>,
    ) -> [Subscription; 3] {
        let (of_state, of_wish, of_save) = (id.clone(), id.clone(), id.clone());
        [
            cx.subscribe(document, move |this, _, state: &DocumentState, cx| {
                if let Some(file) = this.files.get_mut(&of_state) {
                    file.state = state.clone();
                    cx.notify();
                }
            }),
            cx.subscribe(document, move |_, document, wish: &Wish, cx| {
                Self::on_wish(&of_wish, &document, wish, cx);
            }),
            // Nobody has asked for it, so it does not change the text under the user's hand.
            cx.subscribe(document, move |this, _, _: &SaveDue, cx| {
                tracing::debug!(path = of_save.path, "a file is saved by itself");
                this.save(vec![of_save.clone()], false, cx).detach();
            }),
        ]
    }

    /// Tells once the file is there or could not be read. An end that never comes is dropped, as when it was
    /// closed.
    pub(crate) fn when_opened(&mut self, id: &FileId) -> oneshot::Receiver<()> {
        let (sender, end) = oneshot::channel();
        if let Some(file) = self.files.get_mut(id) {
            match &file.document {
                Loadable::Loading => file.waiting.push(sender),
                // It is there already, and who waits has only to look.
                _ => drop(sender),
            }
        }
        end
    }

    /// Closes the file. What was not saved is gone, so the user is asked before.
    pub fn close(&mut self, file: &FileId, cx: &mut Context<Self>) {
        if self.files.remove(file).is_some() {
            cx.notify();
        }
    }

    /// Closes all files, as [`Self::close`] does.
    pub fn close_all(&mut self, cx: &mut Context<Self>) {
        self.files.clear();
        cx.notify();
    }

    /// Nobody has watched the files for a while, as when their folder was gone.
    pub fn read_disk(&self, cx: &mut Context<Self>) {
        for file in self.files.values() {
            if let Some(document) = file.document.ready() {
                document.update(cx, Document::read_disk);
            }
        }
    }

    /// The window works over the folder again, so its open files need their language servers.
    pub fn return_to_servers(&self, cwd: &Path, cx: &mut Context<Self>) {
        for document in self.documents_in(cwd) {
            document.update(cx, Document::return_to_servers);
        }
    }

    // Saving

    /// Saves the files, those that are open, and tells of each that was not saved by [`Event::NotSaved`].
    /// `formats` says whether a language server formats them first. The answer is the first that was not
    /// saved.
    pub fn save(
        &mut self,
        files: Vec<FileId>,
        formats: bool,
        cx: &mut Context<Self>,
    ) -> Task<Option<FileId>> {
        let saves = files.into_iter().filter_map(|file| {
            let document = self.document(&file)?;
            let end = document.update(cx, |document, cx| {
                document.set_formats_on_save(formats);
                document.save(cx)
            });
            Some(async move { (file, end.await) })
        });
        let saves: Vec<_> = saves.collect();
        cx.spawn(async move |this, cx| {
            let mut first = None;
            for (file, end) in join_all(saves).await {
                let error = match end {
                    Ok(Ok(())) => continue,
                    Ok(Err(error)) => error,
                    Err(_) => {
                        tracing::debug!(
                            path = file.path,
                            "closed while it was saved"
                        );
                        continue;
                    }
                };
                first.get_or_insert_with(|| file.clone());
                update(&this, cx, |_, cx| cx.emit(Event::NotSaved { file, error }));
            }
            first
        })
    }

    /// How long after the last letter each file is saved by itself, `None` is never.
    pub fn set_autosave(&mut self, delay: Option<Duration>, cx: &mut Context<Self>) {
        if self.autosave == delay {
            return;
        }
        self.autosave = delay;
        for file in self.files.values() {
            if let Some(document) = file.document.ready() {
                document.update(cx, |document, cx| document.set_autosave(delay, cx));
            }
        }
    }

    // The colours

    /// The language of the open file is another one than its name says. Until it is closed.
    pub fn set_language(
        &mut self,
        file: &FileId,
        language: &'static Language,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.document(file) else {
            return;
        };
        document.update(cx, |document, cx| document.set_language(language, cx));
        if document.read(cx).state().too_large.is_none() {
            self.need_grammar(language, cx);
        }
        cx.notify();
    }

    /// Gets the grammar of the language, unless the kit has it or it is on its way. A file opens without
    /// waiting for its colours, and gets them then. That they are here is a `notify`: a diff can have been
    /// waiting for them.
    pub fn need_grammar(
        &mut self,
        language: &'static Language,
        cx: &mut Context<Self>,
    ) {
        let name = language.kit_name();
        if !language.is_loaded()
            || has_grammar(language)
            || self.grammars.contains_key(name)
        {
            return;
        }
        let copies = self.copies.clone();
        let loading = cx.spawn(async move |this, cx| {
            let loading = cx.background_spawn(async move {
                Call::new("document", "grammars", language.name)
                    .observe(|| copies.grammars(language))
            });
            let loaded = loading.await;
            update(&this, cx, |this, cx| {
                // One that has none now can have it with the next file.
                this.grammars.remove(name);
                match loaded {
                    Ok(grammars) if grammars.is_empty() => {}
                    Ok(grammars) => {
                        add_grammars(grammars);
                        this.show_colours(language, cx);
                        cx.notify();
                    }
                    // Each file would tell the same.
                    Err(error) => {
                        if this.told.insert(error.to_string()) {
                            cx.emit(Event::NoColours(error));
                        }
                    }
                }
            });
        });
        self.grammars.insert(name, loading);
    }

    /// The open files of the language take their colours over.
    fn show_colours(&self, language: &Language, cx: &mut Context<Self>) {
        let documents = self.files.values();
        for document in documents.filter_map(|it| it.document.ready()) {
            document.update(cx, |document, cx| {
                if document.language().kit_name() == language.kit_name() {
                    document.grammar_is_here(cx);
                }
            });
        }
    }
}

/// Changes the entity from a background task. Returns `false` when it is gone, which is after the window was
/// closed.
pub(crate) fn update<T: 'static>(
    entity: &WeakEntity<T>,
    cx: &mut AsyncApp,
    change: impl FnOnce(&mut T, &mut Context<T>),
) -> bool {
    match entity.update(cx, change) {
        Ok(()) => true,
        Err(error) => {
            tracing::debug!(%error, "the result came after the window was closed");
            false
        }
    }
}
