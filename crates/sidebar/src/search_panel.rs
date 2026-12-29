//! Search in the contents of files: the query, the switches and the results by file. The results
//! come while the search runs.

use std::collections::HashSet;
use std::ops::Range;
use std::time::Duration;

use app_state::{AppState, SearchState, Slot, TextSearch};
use domain::{FileMatches, LineMatch, SearchQuery};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, IndexPath, Selectable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    list::{List, ListDelegate, ListItem, ListState},
    v_flex,
};
use gpui_kit::*;
use ui::{failed, message};

/// How long it waits for the next letter before it searches.
const SEARCH_DELAY: Duration = Duration::from_millis(200);

/// A longer line is cut, the panel is narrow.
const MAX_LINE: usize = 120;

/// How many characters are left before the first match of a line, or it would not be in sight.
const LEAD: usize = 12;

/// So few bytes at the beginning are not worth a cut.
const FEW: usize = 4;

/// All rows have the same height, the list needs it.
const ROW_HEIGHT: Pixels = px(24.);

pub struct SearchPanel {
    state: Entity<AppState>,
    input: Entity<InputState>,
    is_case_sensitive: bool,
    is_whole_word: bool,
    is_regex: bool,
    list: Entity<ListState<Results>>,
    /// The number of the results that are in the list.
    version: usize,
    /// The wait for the next letter, a new one takes its place and that ends it.
    waiting: Option<Task<()>>,
}

impl SearchPanel {
    pub fn new(
        state: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search in files"));
        cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::Change => this.search_later(window, cx),
                    // Also again, after the files have changed.
                    InputEvent::PressEnter { .. } => this.search(window, cx),
                    InputEvent::Focus | InputEvent::Blur => {}
                }
            },
        )
        .detach();
        cx.observe_in(&state, window, |this, _, window, cx| {
            this.take_query(window, cx);
            this.take_results(cx);
            cx.notify();
        })
        .detach();
        let results = Results {
            state: state.clone(),
            collapsed: HashSet::new(),
            rows: Vec::new(),
            selected: None,
        };
        Self {
            state,
            input,
            is_case_sensitive: false,
            is_whole_word: false,
            is_regex: false,
            list: cx.new(|cx| ListState::new(results, window, cx)),
            version: 0,
            waiting: None,
        }
    }

    /// Puts the cursor into the field. The words there are selected, so that the next ones take
    /// their place.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    /// Searches for a text that is selected elsewhere, as it is.
    pub fn search_for(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_regex = false;
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.search(window, cx);
    }

    fn query(&self, cx: &App) -> SearchQuery {
        SearchQuery {
            text: self.input.read(cx).value().to_string(),
            is_case_sensitive: self.is_case_sensitive,
            is_whole_word: self.is_whole_word,
            is_regex: self.is_regex,
        }
    }

    /// The palette can search too (`#`). The field then takes its query, so that it fits the
    /// results. While it waits for the next letter, what the user types here holds.
    fn take_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.state.read(cx).search_query.clone();
        if self.waiting.is_some() || query == self.query(cx) {
            return;
        }
        self.is_case_sensitive = query.is_case_sensitive;
        self.is_whole_word = query.is_whole_word;
        self.is_regex = query.is_regex;
        self.input
            .update(cx, |input, cx| input.set_value(query.text, window, cx));
        self.begin_list(window, cx);
    }

    /// Brings the list up to date when the state has other results.
    fn take_results(&mut self, cx: &mut Context<Self>) {
        let version = self.state.read(cx).search.version;
        if self.version != version {
            self.version = version;
            self.list.update(cx, |list, cx| {
                list.delegate_mut().update_rows(cx);
                cx.notify();
            });
        }
    }

    /// The results of another query are read from the first one.
    fn begin_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| {
            list.delegate_mut().collapsed.clear();
            list.set_selected_index(None, window, cx);
            let first = IndexPath::default();
            list.scroll_to_item(first, ScrollStrategy::Top, window, cx);
        });
    }

    fn search_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.waiting = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let searched = this.update_in(cx, |this, window, cx| {
                this.search(window, cx);
            });
            if let Err(error) = searched {
                tracing::debug!(%error, "the panel was closed before its search");
            }
        }));
    }

    fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.waiting = None;
        self.begin_list(window, cx);
        let query = self.query(cx);
        self.state.update(cx, |state, cx| state.search(query, cx));
    }

    fn switch(
        &self,
        id: &'static str,
        label: &'static str,
        tooltip: &'static str,
        is_on: bool,
        flag: fn(&mut Self) -> &mut bool,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(id)
            .ghost()
            .xsmall()
            .label(label)
            .selected(is_on)
            .tooltip(tooltip)
            .on_click(cx.listener(move |this, _, window, cx| {
                let flag = flag(this);
                *flag = !*flag;
                this.search(window, cx);
            }))
    }
}

/// What is above the list in one line, or in place of it.
fn summary(search: &TextSearch) -> String {
    let count = |count: usize, one: &str, more: &str| match count {
        1 => format!("1 {one}"),
        count => format!("{count} {more}"),
    };
    let files = count(search.files.len(), "file", "files");
    let found = count(search.matches, "match", "matches");
    let found = format!("{found} in {files}");
    match &search.state {
        SearchState::Running if search.is_old || search.files.is_empty() => {
            "Searching…".to_string()
        }
        SearchState::Running => format!("{found}, searching…"),
        SearchState::Done { has_more: true } => {
            format!("The first {found}. There are more, write a longer text.")
        }
        _ => found,
    }
}

const NOTHING: &str = "Nothing found. What git ignores, what is no text and files \
                       over 20 MB are not searched.";

/// A row of the list, by the places in the results.
#[derive(Clone, Copy)]
enum Row {
    File(usize),
    Line(usize, usize),
}

/// The rows for the list of the kit, which draws only those in sight.
struct Results {
    state: Entity<AppState>,
    /// The files whose lines are hidden.
    collapsed: HashSet<String>,
    rows: Vec<Row>,
    selected: Option<IndexPath>,
}

impl Results {
    fn update_rows(&mut self, cx: &App) {
        self.rows.clear();
        for (ix, file) in self.state.read(cx).search.files.iter().enumerate() {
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
        let chevron = match self.collapsed.contains(&file.path) {
            true => IconName::ChevronRight,
            false => IconName::ChevronDown,
        };
        let count: usize = file.lines.iter().map(|it| it.ranges.len()).sum();
        h_flex()
            .id(("search-file", ix))
            .test_support()
            .size_full()
            .gap_1()
            .text_sm()
            .child(
                Icon::new(chevron)
                    .size_4()
                    .text_color(theme.muted_foreground),
            )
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
                "search-line-{file_ix}-{line_ix}"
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

impl ListDelegate for Results {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.rows.len()
    }

    fn item_accessibility_label(
        &self,
        ix: IndexPath,
        cx: &App,
    ) -> Option<SharedString> {
        let files = &self.state.read(cx).search.files;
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
        let files = &self.state.read(cx).search.files;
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
        let (Row::File(file) | Row::Line(file, _)) = row;
        let state = self.state.read(cx);
        let Some(file) = state.search.files.get(file) else {
            return;
        };
        let path = file.path.clone();
        match row {
            Row::File(_) => {
                state.note("toggle search file", &path);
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
                let place = (found.line, column);
                self.state.update(cx, |state, cx| {
                    state.open_match(path, place, length, cx);
                });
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

impl Render for SearchPanel {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let search = &self.state.read(cx).search;
        let has_files = !search.files.is_empty();
        let content = match &search.state {
            SearchState::Idle => {
                message("Type to search in the files of the folder.", cx)
            }
            SearchState::Failed(error) => {
                let state = self.state.clone();
                failed("retry-search", error, move |_, _, cx| {
                    state.update(cx, |state, cx| state.retry(Slot::Search, cx));
                })
            }
            SearchState::BadPattern(reason) => div()
                .id("search-error")
                .test_support()
                .px_2()
                .text_xs()
                .text_color(cx.theme().danger)
                .child(format!("This is no regular expression: {reason}."))
                .into_any_element(),
            SearchState::Done { .. } if !has_files => message(NOTHING, cx),
            _ => message(summary(search), cx),
        };
        let list = has_files.then(|| {
            let list = List::new(&self.list).size_full();
            div().flex_1().min_h_0().child(list)
        });

        let case = self.switch(
            "search-case",
            "Aa",
            "Match case",
            self.is_case_sensitive,
            |this| &mut this.is_case_sensitive,
            cx,
        );
        let word = self.switch(
            "search-word",
            "ab",
            "Match whole word",
            self.is_whole_word,
            |this| &mut this.is_whole_word,
            cx,
        );
        let regex = self.switch(
            "search-regex",
            ".*",
            "Use a regular expression",
            self.is_regex,
            |this| &mut this.is_regex,
            cx,
        );

        v_flex()
            .size_full()
            .gap_2()
            .child(
                Input::new(&self.input)
                    .small()
                    .cleanable(true)
                    .prefix(Icon::new(IconName::Search).small())
                    .suffix(h_flex().gap_0p5().child(case).child(word).child(regex)),
            )
            .child(content)
            .children(list)
    }
}

#[cfg(test)]
mod tests {
    use super::{LineMatch, shortened};

    // A list with one range is meant here, it is no mistake for `collect`.
    #[allow(clippy::single_range_in_vec_init)]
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
