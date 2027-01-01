//! What the window decides about the open files: each has a tab, and the actions are about that of the selected
//! one. The files themselves are in [`Documents`].

use std::collections::HashSet;

use document::{Document, DocumentState, Documents, Event, FileId, LineEnding};
use document::{NotSaved, OpenFile};
use gpui_kit::{App, Context, Entity};
use language::Language;
use serde_json::{Value, json};

use crate::data::{EditorTab, TabOf};
use crate::{NoticeLevel, WindowState};

impl WindowState {
    /// Draws the open files, and does what they cannot do by themselves.
    pub(crate) fn follow_documents(
        documents: &Entity<Documents>,
        cx: &mut Context<Self>,
    ) {
        cx.observe(documents, |this, _, cx| this.changed(cx))
            .detach();
        cx.subscribe(documents, |this, _, event, cx| match event {
            Event::NotOpened(error) => {
                this.report("The file cannot be opened", error, cx);
            }
            Event::NotSaved { file, error } => this.tell_not_saved(file, error, cx),
            Event::NoColours(error) => this.report("No colours", error, cx),
            // The answer for a file that is out of sight by now leads nowhere.
            Event::Show { from, .. } | Event::Choose { from, .. }
                if !this.has_tab_of(from) =>
            {
                tracing::debug!(path = from.path, "the user has gone elsewhere");
            }
            Event::Show { from, path, at } => this.show_place(from, path, *at, cx),
            Event::Choose { from, found } => {
                let title = "Definitions".to_string();
                this.show_places(&from.cwd, title, found.clone(), cx);
            }
            Event::NoActions => {
                let message =
                    "The language server has nothing to offer at the caret.";
                let title = "No code actions";
                Self::show(NoticeLevel::Warning, title, message.into(), cx);
            }
            Event::Edited {
                what,
                files,
                opened,
            } => Self::tell_edited(what, *files, *opened, cx),
            Event::NotActed(why) => {
                let title = "The action was not done";
                Self::show(NoticeLevel::Warning, title, why.clone(), cx);
            }
            Event::OpenedBehind(file) => this.add_behind(file, cx),
            Event::GivenUp(file) => {
                let tab = EditorTab::of(file.clone());
                let desks = this.data.desks().filter(|it| it.tabs.contains(&tab));
                let holders =
                    desks.filter_map(|it| Some(it.workspace.as_ref()?.id.clone()));
                for workspace in holders.collect::<Vec<_>>() {
                    let tab = tab.clone();
                    this.remove_tab(&TabOf { workspace, tab }, cx);
                }
            }
        })
        .detach();
    }

    fn has_tab_of(&self, file: &FileId) -> bool {
        self.data.tabs.contains(&EditorTab::of(file.clone()))
    }

    /// Gives a tab to a file that was opened to be edited. The user can have left the workspace of the edit
    /// meanwhile.
    fn add_behind(&mut self, file: &FileId, cx: &mut Context<Self>) {
        let tab = EditorTab::of(file.clone());
        let over = self.data.desks().position(|it| it.is_over(&file.cwd));
        // Without a tab nobody would know of the text, so one of no known folder is here.
        let desk = self.data.desks_mut().nth(over.unwrap_or_default());
        if let Some(desk) = desk
            && !desk.tabs.contains(&tab)
        {
            desk.tabs.push(tab);
            self.changed(cx);
        }
    }

    /// The document has written it to the log. What the user can do is above its text.
    fn tell_not_saved(
        &self,
        file: &FileId,
        error: &NotSaved,
        cx: &mut Context<Self>,
    ) {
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
            NotSaved::Failed(error) => (NoticeLevel::Error, error.to_string()),
        };
        let tab = EditorTab::of(file.clone());
        let name = self.with_workspace(tab.name().to_string(), &tab);
        Self::show(level, &format!("{name} was not saved"), message, cx);
    }

    fn tell_edited(what: &str, files: usize, opened: usize, cx: &mut Context<Self>) {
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
        Self::show(NoticeLevel::Success, &title, message, cx);
    }

    // What is open

    /// The open files. `None` when the window cannot open any.
    #[must_use]
    pub fn documents(&self) -> Option<&Entity<Documents>> {
        self.documents.as_ref()
    }

    /// Whether there is a folder whose files can be opened.
    #[must_use]
    pub fn offers_documents(&self) -> bool {
        let workspace = self.data.workspace.as_ref();
        self.documents.is_some() && workspace.is_some_and(|it| !it.missing)
    }

    /// The file of the tab. `None` for a tab of another kind, and for one that was not shown yet.
    #[must_use]
    pub fn file_of<'a>(&self, tab: &EditorTab, cx: &'a App) -> Option<&'a OpenFile> {
        let documents = self.documents.as_ref()?;
        documents.read(cx).file(&tab.file()?)
    }

    /// The file of the selected tab.
    #[must_use]
    pub fn active_file<'a>(&self, cx: &'a App) -> Option<&'a OpenFile> {
        self.file_of(self.data.active_tab()?, cx)
    }

    /// The files of the folder that the tools work over which are open with a text that is not saved, by their
    /// paths in it.
    #[must_use]
    pub fn unsaved(&self, cx: &App) -> HashSet<String> {
        let (Some(documents), Some(cwd)) = (&self.documents, self.data.cwd()) else {
            return HashSet::new();
        };
        let files = documents.read(cx).files();
        files
            .filter(|(id, file)| id.cwd == cwd && file.state.is_unsaved)
            .map(|(id, _)| id.path.clone())
            .collect()
    }

    pub(crate) fn document_of(
        &self,
        tab: &EditorTab,
        cx: &App,
    ) -> Option<Entity<Document>> {
        self.file_of(tab, cx)?.document.ready().cloned()
    }

    pub(crate) fn active_document(
        &self,
        cx: &App,
    ) -> Option<(EditorTab, Entity<Document>)> {
        let tab = self.data.active_tab()?;
        Some((tab.clone(), self.document_of(tab, cx)?))
    }

    pub(crate) fn open_document(&mut self, tab: &EditorTab, cx: &mut Context<Self>) {
        if let (Some(documents), Some(file)) = (&self.documents, tab.file()) {
            documents.update(cx, |it, cx| it.open(file, cx));
        }
    }

    /// Nobody has watched the files for a while, as when their folder was gone.
    pub(crate) fn look_at_files(&mut self, cx: &mut Context<Self>) {
        if let Some(documents) = &self.documents {
            documents.update(cx, |it, cx| it.read_disk(cx));
        }
    }

    /// For the journal of problems: the files whose text is not simply that of the disk, and of those that are
    /// only in workspaces out of sight the number of the unsaved ones.
    pub(crate) fn documents_snapshot(&self, cx: &App) -> Value {
        let Some(documents) = &self.documents else {
            return Value::Null;
        };
        let (here, elsewhere): (Vec<_>, Vec<_>) = documents
            .read(cx)
            .files()
            .partition(|(id, _)| self.has_tab_of(id));
        let elsewhere = elsewhere.iter().filter(|(_, it)| it.state.is_unsaved);
        let files = here.into_iter().filter(|(_, it)| {
            let is_plain = DocumentState {
                has_changes: it.state.has_changes,
                ..DocumentState::default()
            };
            it.state != is_plain
        });
        let states = files
            .map(|(file, it)| (file.path.clone(), format!("{:?}", it.state).into()));
        json!({
            "states": Value::Object(states.collect()),
            "unsaved_elsewhere": elsewhere.count(),
            "active": self.active_file(cx).map(|it| it.document.status()),
        })
    }

    // The language

    /// The language of the selected file is another one than its name says. Until it is closed.
    pub fn set_language(
        &mut self,
        language: &'static Language,
        cx: &mut Context<Self>,
    ) {
        let tab = self.data.active_tab().cloned();
        let file = tab.as_ref().and_then(EditorTab::file);
        if let (Some(documents), Some(file)) = (&self.documents, file) {
            self.note("set language", format!("{} {}", file.path, language.name));
            documents.update(cx, |it, cx| it.set_language(&file, language, cx));
        }
    }

    /// Ends all lines of the selected file so.
    pub fn set_line_ending(&mut self, ending: LineEnding, cx: &mut Context<Self>) {
        if let Some((tab, document)) = self.active_document(cx) {
            self.note("set line ending", format!("{} {ending:?}", tab.path));
            document.update(cx, |it, cx| it.set_line_ending(ending, cx));
            self.changed(cx);
        }
    }

    /// Something else than an open file is drawn in this language, such as a diff.
    pub(crate) fn need_grammar(
        &self,
        language: &'static Language,
        cx: &mut Context<Self>,
    ) {
        if let Some(documents) = &self.documents {
            documents.update(cx, |it, cx| it.need_grammar(language, cx));
        }
    }

    // The formatting

    /// Formats the file of the selected tab, or only what is selected in it.
    pub fn format_file(&mut self, only_selected: bool, cx: &mut Context<Self>) {
        let Some((tab, document)) = self.active_document(cx) else {
            return;
        };
        let detail = format!("{}, only selected: {only_selected}", tab.path);
        self.note("format file", detail);
        let formatted =
            document.update(cx, |document, cx| document.format(only_selected, cx));
        cx.spawn(async move |this, cx| {
            if let Err(why) = formatted.await {
                crate::update(&this, cx, |_, cx| {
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
        let Some((tab, document)) = self.active_document(cx) else {
            return;
        };
        self.note("overwrite file", &tab.path);
        document.update(cx, document::Document::keep_mine);
        self.save_tabs(vec![tab], cx).detach();
    }

    /// Goes on with the text of the editor, a later save writes it.
    pub fn keep_file(&mut self, cx: &mut Context<Self>) {
        if let Some((tab, document)) = self.active_document(cx) {
            self.note("keep the text of the editor", &tab.path);
            document.update(cx, document::Document::keep_mine);
        }
    }

    /// Puts the text of the disk in place of that of the editor. An undo takes it back.
    pub fn load_file_from_disk(&mut self, cx: &mut Context<Self>) {
        if let Some((tab, document)) = self.active_document(cx) {
            self.note("load file from disk", &tab.path);
            document.update(cx, document::Document::take_disk);
        }
    }

    /// Looks at the file again, as whether it can be written now.
    pub fn check_file(&mut self, cx: &mut Context<Self>) {
        if let Some((tab, document)) = self.active_document(cx) {
            self.note("check file", &tab.path);
            document.update(cx, document::Document::read_disk);
        }
    }
}
