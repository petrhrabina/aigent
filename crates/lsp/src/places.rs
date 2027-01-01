//! A list of places in the code that a language server has named: where a name is used, implemented or
//! defined. It has the lines of the files, of the open ones as they are in the editor.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use diagnostics::Call;
use explorer::Files;
use gpui_kit::{App, AppContext as _, Context, Task};
use search::{FileMatches, LineMatch};

use crate::{Definition, Utf16Position, in_line};

/// More places are of no use to read through.
const MOST: usize = 2000;

type Lines = BTreeMap<String, Vec<Range<Utf16Position>>>;

/// The list as it is now.
#[derive(Default)]
pub struct Found {
    /// The folder of the document that was asked about.
    pub cwd: PathBuf,
    /// What they are, such as "References to open". Empty before the first list.
    pub title: String,
    /// The files with the lines of the places.
    pub files: Vec<FileMatches>,
    /// How many places there are.
    pub count: usize,
    /// There are more of them.
    pub has_more: bool,
    /// The server or the disk has not answered yet.
    pub is_loading: bool,
    /// Why there is no list.
    pub error: Option<String>,
    /// Grows whenever `files` is another.
    pub version: usize,
}

/// The list of places. That it is another is a `notify`.
#[derive(Default)]
pub struct Places {
    found: Found,
    reading: Option<Task<()>>,
}

impl Places {
    /// The list as it is now.
    #[must_use]
    pub fn found(&self) -> &Found {
        &self.found
    }

    /// Whether somebody has asked for a list, also for one that is empty.
    #[must_use]
    pub fn is_listed(&self) -> bool {
        !self.found.title.is_empty()
    }

    /// Begins with an empty list, whose places a server is being asked for.
    pub fn begin(&mut self, cwd: PathBuf, title: String, cx: &mut Context<Self>) {
        self.reading = None;
        self.found = Found {
            cwd,
            title,
            is_loading: true,
            version: self.found.version + 1,
            ..Found::default()
        };
        cx.notify();
    }

    /// The server has not named them.
    pub fn fail(&mut self, why: String, cx: &mut Context<Self>) {
        self.found.is_loading = false;
        self.found.error = Some(why);
        cx.notify();
    }

    /// Shows the places of the list that has begun. `open` is the line of a file that is open and where the
    /// place is in it, `files` reads the lines of the others.
    pub fn show(
        &mut self,
        mut places: Vec<Definition>,
        open: impl Fn(
            &str,
            &Range<Utf16Position>,
            &App,
        ) -> Option<(String, Range<usize>)>,
        files: Option<Arc<dyn Files>>,
        cx: &mut Context<Self>,
    ) {
        places
            .sort_by(|a, b| (&a.path, a.range.start).cmp(&(&b.path, b.range.start)));
        let has_more = places.len() > MOST;
        places.truncate(MOST);
        let count = places.len();
        let (mut known, mut unread) = (BTreeMap::new(), Lines::new());
        for Definition { path, range, .. } in places {
            let Some((line, part)) = open(&path, &range, cx) else {
                unread.entry(path).or_default().push(range);
                continue;
            };
            let line = LineMatch::around(number(&range), &line, part);
            let lines: &mut Vec<_> = known.entry(path).or_default();
            lines.push(line);
        }
        let cwd = self.found.cwd.clone();
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = cx.background_spawn(async move {
                for (path, places) in unread {
                    let lines = lines(files.as_deref(), &cwd, &path, &places);
                    known.insert(path, lines);
                }
                let files = known.into_iter();
                files
                    .map(|(path, lines)| FileMatches { path, lines })
                    .collect()
            });
            let files = read.await;
            let shown = this.update(cx, |this, cx| {
                this.found = Found {
                    files,
                    count,
                    has_more,
                    is_loading: false,
                    version: this.found.version + 1,
                    ..std::mem::take(&mut this.found)
                };
                cx.notify();
            });
            if let Err(error) = shown {
                tracing::debug!(%error, "places came after the window was closed");
            }
        }));
    }

    /// Another workspace is shown, so the places are of no use.
    pub fn forget(&mut self, cx: &mut Context<Self>) {
        self.reading = None;
        self.found = Found {
            version: self.found.version + 1,
            ..Found::default()
        };
        cx.notify();
    }
}

/// The lines of a file that is not open. A place is of use without its line too, and why it has none is in
/// the log.
fn lines(
    files: Option<&dyn Files>,
    cwd: &Path,
    path: &str,
    places: &[Range<Utf16Position>],
) -> Vec<LineMatch> {
    let numbers: Vec<_> = places.iter().map(number).collect();
    let read = files.and_then(|files| {
        let call = Call {
            is_quiet: true,
            ..Call::new("explorer", "lines", path)
        };
        let read = call.observe(|| files.lines(cwd, path, &numbers));
        read.ok()
    });
    let read = read.unwrap_or_else(|| vec![String::new(); places.len()]);
    let lines = read.iter().zip(places).map(|(line, place)| {
        LineMatch::around(number(place), line, in_line(line, place))
    });
    lines.collect()
}

fn number(place: &Range<Utf16Position>) -> usize {
    place.start.line as usize + 1
}
