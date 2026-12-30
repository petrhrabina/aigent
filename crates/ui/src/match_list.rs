//! A list of lines by their files: what a search has found, and the places that a language server has
//! named.

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use diagnostics::note;

use gpui_kit::component::{
    ActiveTheme, Icon, IconName, IndexPath, h_flex,
    list::{ListDelegate, ListItem, ListState},
};
use gpui_kit::{
    AnyElement, App, Context, HighlightStyle, InteractiveElement, IntoElement,
    ParentElement, Pixels, SharedString, Styled, StyledText, TestSupportExt, Window,
    div, px,
};
use search::{FileMatches, LineMatch};

/// A longer line is cut, the panel is narrow.
const MAX_LINE: usize = 120;

/// How many characters are left before the first match of a line, or it would not be in sight.
const LEAD: usize = 12;

/// So few bytes at the beginning are not worth a cut.
const FEW: usize = 4;

/// All rows have the same height, the list needs it.
const ROW_HEIGHT: Pixels = px(24.);

/// A row of the list, by the places in the results.
#[derive(Clone, Copy)]
enum Row {
    File(usize),
    Line(usize, usize),
}

/// The line that the user has chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chosen {
    /// The path of its file.
    pub path: String,
    /// The indexes of the file and of the line in it.
    pub at: (usize, usize),
    /// The line and the column of the first match, from one.
    pub place: (usize, usize),
    /// How many characters the match has.
    pub length: usize,
}

type Files = Box<dyn for<'a> Fn(&'a App) -> &'a [FileMatches]>;
type Open = Rc<dyn Fn(Chosen, &mut App)>;

/// The rows for the list of the kit, which draws only those in sight.
pub struct Matches {
    /// For the ids of the rows.
    name: &'static str,
    files: Files,
    open: Open,
    /// The files whose lines are hidden.
    collapsed: HashSet<String>,
    rows: Vec<Row>,
    selected: Option<IndexPath>,
}

impl Matches {
    /// `name` begins the ids of the rows. `open` is called with the line that was clicked.
    pub fn new(
        name: &'static str,
        files: impl for<'a> Fn(&'a App) -> &'a [FileMatches] + 'static,
        open: impl Fn(Chosen, &mut App) + 'static,
    ) -> Self {
        Self {
            name,
            files: Box::new(files),
            open: Rc::new(open),
            collapsed: HashSet::new(),
            rows: Vec::new(),
            selected: None,
        }
    }

    /// Shows the lines of all files.
    pub fn unfold(&mut self) {
        self.collapsed.clear();
    }

    /// The files are others.
    pub fn update_rows(&mut self, cx: &App) {
        self.rows.clear();
        for (ix, file) in (self.files)(cx).iter().enumerate() {
            self.rows.push(Row::File(ix));
            if !self.collapsed.contains(&file.path) {
                let lines = 0..file.lines.len();
                self.rows.extend(lines.map(|line| Row::Line(ix, line)));
            }
        }
    }

    /// A file with the number of its matches. A click hides its lines.
    fn file(&self, ix: usize, file: &FileMatches, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (name, folder) = match file.path.rsplit_once('/') {
            Some((folder, name)) => (name.to_string(), folder.to_string()),
            None => (file.path.clone(), String::new()),
        };
        let chevron = if self.collapsed.contains(&file.path) {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        };
        let count: usize = file.lines.iter().map(|it| it.ranges.len()).sum();
        h_flex()
            .id((SharedString::from(format!("{}-file", self.name)), ix))
            .test_support()
            .size_full()
            .gap_1()
            .text_sm()
            .child(
                Icon::new(chevron)
                    .size_4()
                    .text_color(theme.muted_foreground),
            )
            .child(crate::file_icon(&file.path, cx).size_4())
            .child(div().flex_shrink_0().child(name))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(folder),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(count.to_string()),
            )
            .into_any_element()
    }

    fn line(
        &self,
        (file_ix, line_ix): (usize, usize),
        found: &LineMatch,
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        let (text, ranges) = shortened(found);
        let mark = HighlightStyle {
            background_color: Some(theme.warning.opacity(0.35)),
            ..HighlightStyle::default()
        };
        let highlights = ranges.into_iter().map(|range| (range, mark));
        h_flex()
            .id(SharedString::from(format!(
                "{}-line-{file_ix}-{line_ix}",
                self.name
            )))
            .test_support()
            .size_full()
            .gap_2()
            .pl_5()
            .text_xs()
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground)
                    .child(format!("{}:", found.line)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    .child(StyledText::new(text).with_highlights(highlights)),
            )
            .into_any_element()
    }
}

impl ListDelegate for Matches {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.rows.len()
    }

    fn item_accessibility_label(
        &self,
        ix: IndexPath,
        cx: &App,
    ) -> Option<SharedString> {
        let files = (self.files)(cx);
        Some(match *self.rows.get(ix.row)? {
            Row::File(file) => files.get(file)?.path.clone().into(),
            Row::Line(file, line) => {
                let line = files.get(file)?.lines.get(line)?;
                format!("{}: {}", line.line, line.text.trim()).into()
            }
        })
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let files = (self.files)(cx);
        let content = match *self.rows.get(ix.row)? {
            Row::File(file) => self.file(file, files.get(file)?, cx),
            Row::Line(file, line) => {
                let found = files.get(file)?.lines.get(line)?;
                self.line((file, line), found, cx)
            }
        };
        let item = ListItem::new(ix.row)
            .w_full()
            .h(ROW_HEIGHT)
            .py_0()
            .pl_1()
            // The scrollbar is over the end of the row.
            .pr_3()
            .rounded(cx.theme().radius)
            .child(content);
        Some(item)
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = ix;
    }

    /// A click or the key Enter: hides the lines of a file, or opens the file at the match.
    fn confirm(
        &mut self,
        _: bool,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        let row = self.selected.and_then(|ix| self.rows.get(ix.row));
        let Some(row) = row.copied() else { return };
        let (Row::File(file_ix) | Row::Line(file_ix, _)) = row;
        let Some(file) = (self.files)(cx).get(file_ix) else {
            return;
        };
        let path = file.path.clone();
        match row {
            Row::File(_) => {
                note("toggle file of the list", &path);
                if !self.collapsed.remove(&path) {
                    self.collapsed.insert(path);
                }
                self.update_rows(cx);
                cx.notify();
            }
            Row::Line(_, line) => {
                let Some(found) = file.lines.get(line) else {
                    return;
                };
                let (column, length) = found.first();
                let chosen = Chosen {
                    path,
                    at: (file_ix, line),
                    place: (found.line, column),
                    length,
                };
                let open = self.open.clone();
                // Who opens it can change this list.
                cx.defer(move |cx| open(chosen, cx));
            }
        }
    }
}

/// A line without its indentation and cut so that its first match is seen, with the matches moved
/// to their new places.
fn shortened(found: &LineMatch) -> (String, Vec<Range<usize>>) {
    let line = found.text.as_str();
    let mut from = line.len() - line.trim_start().len();
    let first = found.ranges.first().map_or(from, |it| it.start.max(from));
    let mut before = line[from..first].char_indices().rev();
    let mark = match before.nth(LEAD - 1) {
        Some((at, _)) if at > FEW => {
            from += at;
            "…"
        }
        _ => "",
    };
    let to = line.floor_char_boundary(from + MAX_LINE);
    let ranges = found.ranges.iter().filter_map(|range| {
        let (start, end) = (range.start.max(from), range.end.min(to));
        let moved = |at: usize| at - from + mark.len();
        (start < end).then(|| moved(start)..moved(end))
    });
    (format!("{mark}{}", &line[from..to]), ranges.collect())
}

#[cfg(test)]
mod tests {
    use super::{LineMatch, shortened};

    // A list with one range is meant here, it is no mistake for `collect`.
    #[test]
    fn line_is_shown_without_its_indent_and_the_matches_move_with_it() {
        let found = |text: &str, ranges| LineMatch {
            line: 1,
            cut: 0,
            text: text.into(),
            ranges,
        };
        assert_eq!(
            shortened(&found("    let total = total();", vec![8..13, 16..21])),
            ("let total = total();".into(), vec![4..9, 12..17])
        );
        let (text, ranges) = shortened(&found(&"č".repeat(100), vec![0..200]));
        assert_eq!((text.len(), ranges), (120, vec![0..120]));

        // A match far from the beginning is seen all the same.
        let far = format!("  {}needle needle", "é".repeat(90));
        let (text, ranges) = shortened(&found(&far, vec![182..188, 189..195]));
        assert_eq!(text, format!("…{}needle needle", "é".repeat(12)));
        let marked: Vec<_> = ranges.into_iter().map(|it| &text[it]).collect();
        assert_eq!(marked, ["needle", "needle"]);
    }
}
