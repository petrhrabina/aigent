//! Search in the contents of files: the query, the switches and the results by file.

use std::collections::HashSet;
use std::ops::Range;
use std::time::Duration;

use app_state::{AppState, Loadable, Slot, update};
use domain::{FileMatches, LineMatch, SearchQuery};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Selectable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ui::{failed, message};

/// How long it waits for the next letter before it searches.
const SEARCH_DELAY: Duration = Duration::from_millis(200);

/// How many lines with a match are drawn. The real list will draw only those in sight.
const SHOWN_LINES: usize = 300;

/// A longer line is cut, the panel is narrow.
const MAX_LINE: usize = 120;

pub struct SearchPanel {
    state: Entity<AppState>,
    input: Entity<InputState>,
    is_case_sensitive: bool,
    is_whole_word: bool,
    /// The files whose lines are hidden.
    collapsed: HashSet<String>,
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
        cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_later(cx);
            }
        })
        .detach();
        cx.observe_in(&state, window, |this, _, window, cx| {
            this.take_query(window, cx);
            cx.notify();
        })
        .detach();
        Self {
            state,
            input,
            is_case_sensitive: false,
            is_whole_word: false,
            collapsed: HashSet::new(),
            waiting: None,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let handle = self.input.read(cx).focus_handle(cx);
        handle.focus(window, cx);
    }

    fn query(&self, cx: &App) -> SearchQuery {
        SearchQuery {
            text: self.input.read(cx).value().to_string(),
            is_case_sensitive: self.is_case_sensitive,
            is_whole_word: self.is_whole_word,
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
        self.collapsed.clear();
        self.input
            .update(cx, |input, cx| input.set_value(query.text, window, cx));
    }

    fn search_later(&mut self, cx: &mut Context<Self>) {
        self.waiting = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            update(&this, cx, |this, cx| this.search(cx));
        }));
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        self.waiting = None;
        self.collapsed.clear();
        let query = self.query(cx);
        self.state.update(cx, |state, cx| state.search(query, cx));
    }

    fn toggle(
        &self,
        id: &'static str,
        label: &'static str,
        tooltip: &'static str,
        is_on: bool,
    ) -> Button {
        Button::new(id)
            .ghost()
            .xsmall()
            .label(label)
            .selected(is_on)
            .tooltip(tooltip)
    }

    fn results(
        &self,
        files: &[FileMatches],
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let lines: usize = files.iter().map(|it| it.lines.len()).sum();
        let summary = match (files.len(), lines) {
            (1, 1) => "1 line in 1 file".to_string(),
            (1, lines) => format!("{lines} lines in 1 file"),
            (files, lines) => format!("{lines} lines in {files} files"),
        };
        let mut left = SHOWN_LINES;
        let files = files.iter().enumerate().map(|(ix, file)| {
            let shown = file.lines.len().min(left);
            left -= shown;
            self.file(ix, file, shown, cx)
        });
        v_flex()
            .w_full()
            .gap_1()
            .child(message(summary, cx))
            .children(files.collect::<Vec<_>>())
            .when(lines > SHOWN_LINES, |this| {
                this.child(message(
                    format!("Only the first {SHOWN_LINES} lines are shown."),
                    cx,
                ))
            })
    }

    /// A file and its lines below it. A click on the file hides them.
    fn file(
        &self,
        ix: usize,
        file: &FileMatches,
        shown: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_collapsed = self.collapsed.contains(&file.path);
        let (name, folder) = match file.path.rsplit_once('/') {
            Some((folder, name)) => (name.to_string(), folder.to_string()),
            None => (file.path.clone(), String::new()),
        };
        let chevron = if is_collapsed {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        };
        let path = file.path.clone();
        let header = h_flex()
            .id(("search-file", ix))
            .test_support()
            .w_full()
            .gap_1()
            .px_1()
            .py_0p5()
            .text_sm()
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(|this| this.bg(theme.sidebar_accent))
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
                    .child(file.lines.len().to_string()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let state = this.state.read(cx);
                state.note("toggle search file", &path);
                if !this.collapsed.remove(&path) {
                    this.collapsed.insert(path.clone());
                }
                cx.notify();
            }));

        let lines = file.lines.iter().take(shown).enumerate();
        let lines = lines
            .map(|(line_ix, found)| self.line(ix, line_ix, &file.path, found, cx));
        v_flex()
            .w_full()
            .child(header)
            .when(!is_collapsed, |this| this.children(lines))
    }

    fn line(
        &self,
        file_ix: usize,
        line_ix: usize,
        path: &str,
        found: &LineMatch,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (text, ranges) = shortened(found);
        let mark = HighlightStyle {
            background_color: Some(theme.warning.opacity(0.35)),
            ..HighlightStyle::default()
        };
        let highlights = ranges.into_iter().map(|range| (range, mark));
        let (state, path, number) =
            (self.state.clone(), path.to_string(), found.line);
        h_flex()
            .id(SharedString::from(format!(
                "search-line-{file_ix}-{line_ix}"
            )))
            .test_support()
            .w_full()
            .gap_2()
            .pl_6()
            .pr_1()
            .py_0p5()
            .text_xs()
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(|this| this.bg(theme.sidebar_accent))
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground)
                    .child(format!("{number}:")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    .child(StyledText::new(text).with_highlights(highlights)),
            )
            .on_click(move |_, _, cx| {
                state.update(cx, |state, cx| {
                    state.open_file_at(path.clone(), number, cx)
                });
            })
    }
}

/// A line without its indentation and cut, with the matches moved to their new places.
fn shortened(found: &LineMatch) -> (String, Vec<Range<usize>>) {
    let trimmed = found.text.trim_start();
    let offset = found.text.len() - trimmed.len();
    let mut end = trimmed.len().min(MAX_LINE);
    while !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    let ranges = found.ranges.iter().filter_map(|range| {
        let start = range.start.checked_sub(offset)?;
        let range = start..(range.end - offset).min(end);
        (range.start < range.end).then_some(range)
    });
    (trimmed[..end].to_string(), ranges.collect())
}

impl Render for SearchPanel {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = self.state.read(cx);
        let has_query = !state.search_query.text.is_empty();
        let results = match &state.search {
            _ if !has_query => {
                message("Type to search in the files of the folder.", cx)
            }
            Loadable::Loading => message("Searching…", cx),
            Loadable::Failed(error) => {
                let state = self.state.clone();
                failed("retry-search", error, move |_, _, cx| {
                    state.update(cx, |state, cx| state.retry(Slot::Search, cx));
                })
            }
            Loadable::Ready(files) if files.is_empty() => {
                message("Nothing found.", cx)
            }
            Loadable::Ready(files) => self.results(files, cx).into_any_element(),
        };

        let case = self
            .toggle("search-case", "Aa", "Match case", self.is_case_sensitive)
            .on_click(cx.listener(|this, _, _, cx| {
                this.is_case_sensitive = !this.is_case_sensitive;
                this.search(cx);
            }));
        let word = self
            .toggle("search-word", "ab", "Match whole word", self.is_whole_word)
            .on_click(cx.listener(|this, _, _, cx| {
                this.is_whole_word = !this.is_whole_word;
                this.search(cx);
            }));

        v_flex()
            .size_full()
            .gap_2()
            .child(
                Input::new(&self.input)
                    .small()
                    .cleanable(true)
                    .prefix(Icon::new(IconName::Search).small())
                    .suffix(h_flex().gap_0p5().child(case).child(word)),
            )
            .child(
                div()
                    .id("search-results")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(results),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{LineMatch, shortened};

    // A list with one range is meant here, it is no mistake for `collect`.
    #[allow(clippy::single_range_in_vec_init)]
    #[test]
    fn line_is_shown_without_its_indent_and_the_matches_move_with_it() {
        let found = LineMatch {
            line: 1,
            text: "    let total = total();".into(),
            ranges: vec![8..13, 16..21],
        };
        assert_eq!(
            shortened(&found),
            ("let total = total();".into(), vec![4..9, 12..17])
        );
        let long = LineMatch {
            line: 1,
            text: format!("{}č", "a".repeat(119)),
            ranges: vec![118..121],
        };
        let (text, ranges) = shortened(&long);
        assert_eq!((text.len(), ranges), (119, vec![118..119]));
    }
}
