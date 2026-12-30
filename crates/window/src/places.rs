//! What the window does with the places in the code that a language server has named: it asks for them, shows
//! more of them as a list in the sidebar and jumps to a single one.

use gpui_kit::{App, Context, Entity};
use lsp::{Definition, Places, Relation};
use std::path::Path;

use crate::data::{EditorTab, Panel, Reveal, TabKind};
use crate::{NoticeLevel, WindowState, update};

impl WindowState {
    /// The list of places that the sidebar shows.
    #[must_use]
    pub fn places(&self) -> &Entity<Places> {
        &self.places
    }

    /// Finds what has to do with the name at the caret. References are always a list. A single place
    /// of another kind is where the user wants to go.
    pub fn find_related(&mut self, relation: Relation, cx: &mut Context<Self>) {
        let Some((tab, document)) = self.active_document(cx) else {
            return;
        };
        self.note("find related places", format!("{relation:?} {}", tab.path));
        let Some((at, name)) = document.read(cx).name_at_caret(cx) else {
            return;
        };
        let what = match relation {
            Relation::References => "References to",
            Relation::Implementations => "Implementations of",
            Relation::Types => "The type of",
        };
        let title = format!("{what} {name}");
        if relation == Relation::References {
            self.begin_places(&tab.cwd, title.clone(), cx);
        }
        let asked = document.update(cx, |document, cx| {
            document.ask("related places", |it| it.related(relation, at), cx)
        });
        self.placing = Some(cx.spawn(async move |this, cx| {
            let found = asked.await;
            update(&this, cx, |this, cx| match (relation, found) {
                (Relation::References, Ok(found)) => {
                    this.show_places(&tab.cwd, title, found, cx);
                }
                (Relation::References, Err(error)) => {
                    let why = error.to_string();
                    this.places.update(cx, |it, cx| it.fail(why, cx));
                }
                (_, Ok(found)) => match &found[..] {
                    [] => {
                        let message = "The language server knows of none.";
                        Self::show(NoticeLevel::Warning, &title, message.into(), cx);
                    }
                    [one] => this.jump_from(&tab, one, cx),
                    _ => this.show_places(&tab.cwd, title, found, cx),
                },
                (_, Err(error)) => {
                    let message = error.to_string();
                    Self::show(NoticeLevel::Warning, &title, message, cx);
                }
            });
        }));
    }

    fn jump_from(
        &mut self,
        from: &EditorTab,
        to: &Definition,
        cx: &mut Context<Self>,
    ) {
        let tab = EditorTab {
            path: to.path.clone(),
            ..from.clone()
        };
        self.jump(tab, Reveal::Server(to.range.start), cx);
    }

    /// Opens the panel with an empty list for a document of this folder.
    fn begin_places(&mut self, cwd: &Path, title: String, cx: &mut Context<Self>) {
        let cwd = cwd.to_path_buf();
        self.places.update(cx, |it, cx| it.begin(cwd, title, cx));
        self.open_panel(Panel::Places, cx);
    }

    /// Shows the places as a list with their lines. `cwd` is the folder of the document that has
    /// named them.
    pub(crate) fn show_places(
        &mut self,
        cwd: &Path,
        title: String,
        found: Vec<Definition>,
        cx: &mut Context<Self>,
    ) {
        self.begin_places(cwd, title, cx);
        let files = self.explorer.as_ref().map(|it| it.read(cx).files());
        self.places.clone().update(cx, |places, cx| {
            let line = |path: &str, range: &_, cx: &App| {
                let tab = EditorTab {
                    cwd: cwd.to_path_buf(),
                    path: path.to_string(),
                    kind: TabKind::File,
                };
                let document = self.document_of(&tab, cx)?;
                Some(document.read(cx).line_with(range))
            };
            places.show(found, line, files, cx);
        });
    }

    /// Goes to a place of the list, by the indexes of its file and of its line there. The arrow back
    /// returns.
    pub fn open_place(
        &mut self,
        (file, line): (usize, usize),
        cx: &mut Context<Self>,
    ) {
        let places = self.places.read(cx).found();
        let Some(file) = places.files.get(file) else {
            return;
        };
        let Some(found) = file.lines.get(line) else {
            return;
        };
        let (column, length) = found.first();
        let place = Reveal::Place(found.line, column);
        let tab = EditorTab {
            cwd: places.cwd.clone(),
            path: file.path.clone(),
            kind: TabKind::File,
        };
        self.note("open place", format!("{}:{}", tab.path, found.line));
        self.jump(tab, place, cx);
        self.data.reveal_length = length;
    }

    pub(crate) fn forget_places(&mut self, cx: &mut Context<Self>) {
        self.placing = None;
        self.places.update(cx, Places::forget);
    }
}
