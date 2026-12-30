//! A list of places in the code that a language server has named: where a name is used, implemented or
//! defined. It has the lines of the files, of the open ones as they are in the editor.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::PathBuf;

use diagnostics::Call;
use document::in_line;
use domain::{BackendError, CopyError, Definition, Relation, Utf16Position};
use gpui_kit::{AppContext as _, Context};
use search::{FileMatches, LineMatch};

use crate::code_data::Places;
use crate::data::{EditorTab, Panel, Reveal, TabKind};
use crate::{AppState, NoticeLevel, update};

/// More places are of no use to read through.
const MOST: usize = 2000;

type Lines = BTreeMap<String, Vec<Range<Utf16Position>>>;

impl AppState {
    /// Finds what has to do with the name at the caret. References are always a list. A single place
    /// of another kind is where the user wants to go.
    pub fn find_related(&mut self, relation: Relation, cx: &mut Context<Self>) {
        let Some((tab, document)) = self.active_document() else {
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
            self.begin_places(tab.cwd.clone(), title.clone(), cx);
        }
        let asked = document.update(cx, |document, cx| {
            document.ask("related places", |it| it.related(relation, at), cx)
        });
        self.placing = Some(cx.spawn(async move |this, cx| {
            let found = asked.await;
            update(&this, cx, |this, cx| match (relation, found) {
                (Relation::References, Ok(found)) => {
                    this.show_places(&tab, title, found, cx);
                }
                (Relation::References, Err(error)) => {
                    this.data.places.is_loading = false;
                    this.data.places.error = Some(message_of(error));
                    this.changed(cx);
                }
                (_, Ok(found)) => match &found[..] {
                    [] => {
                        let message = "The language server knows of none.";
                        Self::show(NoticeLevel::Warning, &title, message.into(), cx);
                    }
                    [one] => this.jump_from(&tab, one, cx),
                    _ => this.show_places(&tab, title, found, cx),
                },
                (_, Err(error)) => {
                    let message = message_of(error);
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

    /// Opens the panel with an empty list.
    fn begin_places(&mut self, cwd: PathBuf, title: String, cx: &mut Context<Self>) {
        self.data.places = Places {
            cwd,
            title,
            is_loading: true,
            version: self.data.places.version + 1,
            ..Places::default()
        };
        self.open_panel(Panel::Places, cx);
    }

    /// Shows the places as a list with their lines. `from` is the tab whose document has named them.
    pub(crate) fn show_places(
        &mut self,
        from: &EditorTab,
        title: String,
        mut found: Vec<Definition>,
        cx: &mut Context<Self>,
    ) {
        self.begin_places(from.cwd.clone(), title, cx);
        found
            .sort_by(|a, b| (&a.path, a.range.start).cmp(&(&b.path, b.range.start)));
        let has_more = found.len() > MOST;
        found.truncate(MOST);
        let count = found.len();
        let (mut open, mut closed) = (BTreeMap::new(), Lines::new());
        for Definition { path, range, .. } in found {
            let document = self.document(from.cwd.clone(), path.clone());
            let Some(document) = document else {
                closed.entry(path).or_default().push(range);
                continue;
            };
            let (line, part) = document.read(cx).line_with(&range);
            let line = LineMatch::around(number(&range), &line, part);
            let lines: &mut Vec<_> = open.entry(path).or_default();
            lines.push(line);
        }
        let files = self.explorer.as_ref().map(|it| it.read(cx).files());
        let cwd = from.cwd.clone();
        self.placing = Some(cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move {
                let mut found = open;
                for (path, places) in closed {
                    let numbers: Vec<_> = places.iter().map(number).collect();
                    let lines = files.as_ref().and_then(|files| {
                        let call = Call {
                            is_quiet: true,
                            ..Call::new("explorer", "lines", &path)
                        };
                        let read =
                            call.observe(|| files.lines(&cwd, &path, &numbers));
                        // The place is of use without its line too, and why it has none is in the log.
                        read.ok()
                    });
                    let lines =
                        lines.unwrap_or_else(|| vec![String::new(); places.len()]);
                    let lines = lines.iter().zip(&places).map(|(line, place)| {
                        LineMatch::around(number(place), line, in_line(line, place))
                    });
                    found.insert(path, lines.collect());
                }
                let found = found.into_iter();
                found
                    .map(|(path, lines)| FileMatches { path, lines })
                    .collect::<Vec<_>>()
            });
            let files = found.await;
            update(&this, cx, |this, cx| {
                let places = &mut this.data.places;
                places.files = files;
                places.count = count;
                places.has_more = has_more;
                places.is_loading = false;
                places.version += 1;
                this.changed(cx);
            });
        }));
    }

    /// Goes to a place of the list, by the indexes of its file and of its line there. The arrow back
    /// returns.
    pub fn open_place(
        &mut self,
        (file, line): (usize, usize),
        cx: &mut Context<Self>,
    ) {
        let places = &self.data.places;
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

    pub(crate) fn forget_places(&mut self) {
        self.placing = None;
        self.data.places = Places {
            version: self.data.places.version + 1,
            ..Places::default()
        };
    }
}

fn number(place: &Range<Utf16Position>) -> usize {
    place.start.line as usize + 1
}

pub(crate) fn message_of(error: CopyError) -> String {
    match error {
        CopyError::Failed(error) => error.message,
        CopyError::OutOfStep | CopyError::Ended => {
            "The language server has no answer now, try it again.".to_string()
        }
    }
}

/// The same for what is kept as a failed load.
pub(crate) fn error_of(error: CopyError) -> BackendError {
    match error {
        CopyError::Failed(error) => error,
        error => BackendError::refused(message_of(error)),
    }
}
