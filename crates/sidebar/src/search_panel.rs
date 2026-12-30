//! Search in the contents of files: the query, the switches and the results by file. The results
//! come while the search runs.

use std::time::Duration;

use app_state::{AppState, SearchState, Slot, TextSearch};
use domain::SearchQuery;
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, IndexPath, Selectable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    list::{List, ListState},
    v_flex,
};
use gpui_kit::{
    App, AppContext, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollStrategy, Styled, Task, TestSupportExt, Window,
    div,
};
use ui::{failed, message};

use crate::match_list::{Results, Source};

/// How long it waits for the next letter before it searches.
const SEARCH_DELAY: Duration = Duration::from_millis(200);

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
        let results = Results::new(state.clone(), Source::Search);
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
            list.delegate_mut().unfold();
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
