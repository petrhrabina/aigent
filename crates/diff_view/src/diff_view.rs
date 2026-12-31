//! The difference of a file from the last commit, or of all of them, or what Claude has changed in a file,
//! side by side or one under the other.
//!
//! `Diff` of the library draws it. It gets a patch with the whole file as its context and folds the
//! unchanged parts itself. The patch comes again whenever the file changes, and what the user looks at
//! stays in its place.

mod lines;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use git::Patch;
use gpui_kit::component::diff::{
    Diff, DiffChangeIndicator, DiffFile, DiffHunkSeparator, DiffLinePosition,
    DiffMode, DiffSide, DiffState,
};
use gpui_kit::component::{ActiveTheme, Sizable, button::Button, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, Styled, Task, TestSupportExt, Window, div,
};
use language::Language;
use loadable::Loadable;
use ui::{failed, loading, message};
use window::{EditorTab, WindowState, update};

/// A longer patch is shown only when the user wants it, as the library prepares all of its lines on
/// the thread of the window. Measured by `cargo run --release -p workbench --example large`.
const LONG: usize = 400_000;

pub struct DiffView {
    state: Entity<WindowState>,
    /// The diffs of the open tabs. Each keeps its place while another one is in sight.
    shown: HashMap<EditorTab, Shown>,
    /// The patch that is being read in the background.
    reading: Option<Reading>,
    /// The diffs that the user wants to see though they are long.
    wanted: HashSet<EditorTab>,
    mode: DiffMode,
}

struct Reading {
    tab: EditorTab,
    patch: Arc<Patch>,
    _task: Task<()>,
}

struct Shown {
    patch: Arc<Patch>,
    content: Content,
}

enum Content {
    /// With the languages whose grammars were not here yet.
    Diff(Entity<DiffState>, Vec<&'static Language>),
    /// With the number of its lines.
    Long(usize),
    /// The library does not understand the patch.
    Broken(String),
}

impl DiffView {
    pub fn new(state: Entity<WindowState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this, _, cx| {
            this.follow(cx);
            cx.notify();
        })
        .detach();
        Self {
            state,
            shown: HashMap::new(),
            reading: None,
            wanted: HashSet::new(),
            mode: DiffMode::Split,
        }
    }

    fn tab(&self, cx: &App) -> Option<EditorTab> {
        let tab = self.state.read(cx).active_tab();
        tab.filter(|tab| tab.kind.is_diff()).cloned()
    }

    /// Takes the patch of the selected tab, if it has not that one.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        self.shown.retain(|tab, _| state.tabs.contains(tab));
        self.wanted.retain(|tab| state.tabs.contains(tab));
        let Some(tab) = self.tab(cx) else {
            return;
        };
        let state = self.state.read(cx);
        let Some(Loadable::Ready(patch)) = state.active_diff(cx) else {
            return;
        };
        if let Some(shown) = self.shown.get_mut(&tab)
            && Arc::ptr_eq(&shown.patch, patch)
        {
            shown.take_colours(cx);
            return;
        }
        if self
            .reading
            .as_ref()
            .is_some_and(|it| it.tab == tab && Arc::ptr_eq(&it.patch, patch))
        {
            return;
        }
        let patch = patch.clone();
        let limit = if self.wanted.contains(&tab) {
            usize::MAX
        } else {
            LONG
        };
        let reading = cx.background_spawn({
            let patch = patch.clone();
            async move { read(&patch, limit) }
        });
        let task = cx.spawn(async move |this, cx| {
            let read = reading.await;
            update(&this, cx, |this, cx| {
                if let Some(Reading { tab, patch, .. }) = this.reading.take() {
                    this.show(tab, patch, read, cx);
                }
            });
        });
        self.reading = Some(Reading {
            tab,
            patch,
            _task: task,
        });
    }

    fn show(
        &mut self,
        tab: EditorTab,
        patch: Arc<Patch>,
        read: Read,
        cx: &mut Context<Self>,
    ) {
        let content = match read {
            Read::Long(lines) => Content::Long(lines),
            Read::Broken(reason) => Content::Broken(reason),
            Read::Files(files) => {
                let (files, without_colours) = with_languages(files);
                let before = self.shown.remove(&tab).map(|it| it.content);
                if let Some(Content::Diff(diff, _)) = before {
                    diff.update(cx, |diff, cx| renew(diff, files, cx));
                    Content::Diff(diff, without_colours)
                } else {
                    let mode = self.mode;
                    let diff =
                        cx.new(|cx| DiffState::new(files, cx).with_mode(mode));
                    Content::Diff(diff, without_colours)
                }
            }
        };
        self.shown.insert(tab, Shown { patch, content });
        cx.notify();
    }

    #[must_use]
    pub fn mode(&self) -> DiffMode {
        self.mode
    }

    /// Side by side, or one under the other. It holds for the diffs opened later too.
    pub fn set_mode(&mut self, mode: DiffMode, cx: &mut Context<Self>) {
        self.state.read(cx).note("diff mode", format!("{mode:?}"));
        self.mode = mode;
        for shown in self.shown.values() {
            if let Content::Diff(diff, _) = &shown.content {
                diff.update(cx, |diff, cx| diff.set_mode(mode, cx));
            }
        }
        cx.notify();
    }

    fn diff(&self, cx: &App) -> Option<&Entity<DiffState>> {
        match &self.shown.get(&self.tab(cx)?)?.content {
            Content::Diff(diff, _) => Some(diff),
            _ => None,
        }
    }

    /// Scrolls to the next change, or to the one before. After the last one comes the first.
    pub fn go_to_change(&mut self, is_next: bool, cx: &mut Context<Self>) {
        if let Some(diff) = self.diff(cx).cloned() {
            diff.update(cx, |diff, cx| {
                if is_next {
                    diff.next_change(cx);
                } else {
                    diff.previous_change(cx);
                }
            });
        }
    }

    fn show_long(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab(cx) {
            self.state.read(cx).note("show a long diff", &tab.path);
            self.shown.remove(&tab);
            self.wanted.insert(tab);
            self.follow(cx);
            cx.notify();
        }
    }

    /// Opens the file on the line that was clicked, or on what is in the place of a removed one.
    fn open_line(&mut self, position: &DiffLinePosition, cx: &mut Context<Self>) {
        let shown = self.tab(cx).and_then(|tab| self.shown.get(&tab));
        let Some(Shown {
            patch,
            content: Content::Diff(diff, _),
        }) = shown
        else {
            return;
        };
        let name = position.path().as_str();
        let files = diff.read(cx).files().iter();
        let Some(index) = files.clone().position(|it| it.path().as_str() == name)
        else {
            return;
        };
        let is_deleted = files
            .clone()
            .nth(index)
            .is_none_or(|it| it.modified_path().is_none());
        let line = match position.side() {
            _ if is_deleted => None,
            DiffSide::Modified => Some(position.line()),
            DiffSide::Original => lines::sections(&patch.text)
                .nth(index)
                .and_then(|section| lines::line_in_new(section, position.line())),
        };
        let path = patch.files.iter().find(|file| file.name == name);
        if let (Some(path), Some(line)) = (path.map(|file| file.path.clone()), line)
        {
            self.state.update(cx, |state, cx| {
                state.open_file_of_diff(path, Some(line), cx);
            });
        }
    }

    /// Why files are not in the patch, and the way to them.
    fn left_out(&self, patch: &Patch, cx: &Context<Self>) -> Vec<AnyElement> {
        let files = patch.left_out.iter().enumerate();
        files
            .map(|(ix, file)| {
                let (state, opened) = (self.state.clone(), file.path.clone());
                h_flex()
                    .id(("left-out", ix))
                    .test_support()
                    .flex_shrink_0()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .text_sm()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().flex_1().min_w_0().child(format!(
                        "{} is not here: {}.",
                        file.path, file.reason
                    )))
                    .child(
                        Button::new(("open-left-out", ix))
                            .xsmall()
                            .label("Open File")
                            .tooltip("Open the file as it is now")
                            .on_click(move |_, _, cx| {
                                let opened = opened.clone();
                                state.update(cx, |state, cx| {
                                    state.open_file_of_diff(opened, None, cx);
                                });
                            }),
                    )
                    .into_any_element()
            })
            .collect()
    }
}

impl Shown {
    /// The grammars that have come since are used from now on.
    fn take_colours(&mut self, cx: &mut Context<DiffView>) {
        if let Content::Diff(diff, without_colours) = &mut self.content {
            let count = without_colours.len();
            without_colours.retain(|language| !document::has_grammar(language));
            if without_colours.len() < count {
                diff.update(cx, DiffState::clear_syntax_highlighter);
            }
        }
    }
}

/// What the background has made of a patch.
enum Read {
    Files(Vec<DiffFile>),
    Long(usize),
    Broken(String),
}

fn read(patch: &Patch, limit: usize) -> Read {
    let lines = patch.text.lines().count();
    if lines > limit {
        return Read::Long(lines);
    }
    match DiffFile::parse(&patch.text) {
        Ok(files) => Read::Files(files),
        Err(error) => {
            let line = error.line();
            let reason = error.message().to_string();
            tracing::error!(line, reason, "a patch cannot be parsed");
            Read::Broken(format!("{reason} (line {line})"))
        }
    }
}

/// The files with their languages by our table, and the languages whose grammars are not here yet.
fn with_languages(files: Vec<DiffFile>) -> (Vec<DiffFile>, Vec<&'static Language>) {
    let mut without = Vec::new();
    let files = files.into_iter().map(|file| {
        let language = Language::of_path(file.path());
        if !document::has_grammar(language) && !without.contains(&language) {
            without.push(language);
        }
        file.with_language(language.kit_name())
    });
    (files.collect(), without)
}

/// Gives the diff other files and keeps the line at the top in its place. Only at the start of the diff
/// it stays there, so that a change which comes before all the others is seen.
fn renew(diff: &mut DiffState, files: Vec<DiffFile>, cx: &mut Context<DiffState>) {
    let place = if is_at_start(diff) {
        None
    } else {
        top_line(diff).and_then(|top| {
            let old = lines_of(diff.files(), top.path(), top.side())?;
            let new = lines_of(&files, top.path(), top.side())?;
            let line = lines::moved_line(&old, &new, top.line())?;
            Some(DiffLinePosition::new(top.path().clone(), top.side(), line))
        })
    };
    // The library goes to the top and folds all again.
    diff.set_files(files, cx);
    if let Some(place) = place {
        diff.scroll_to_line(place, cx);
    }
}

/// The line at the top, of the new file if it has any.
fn top_line(diff: &DiffState) -> Option<DiffLinePosition> {
    let new = diff.top_visible_line(DiffSide::Modified);
    new.or_else(|| diff.top_visible_line(DiffSide::Original))
}

/// Whether nothing that is changed is above the line at the top.
fn is_at_start(diff: &DiffState) -> bool {
    let Some(first) = diff.files().first() else {
        return true;
    };
    let of = |side| lines_of(diff.files(), first.path(), side).unwrap_or_default();
    let (old, new) = (of(DiffSide::Original), of(DiffSide::Modified));
    let same = old.iter().zip(&new).take_while(|(old, new)| old.1 == new.1);
    let same = same.count();
    let is_first = |side, lines: &[(usize, SharedString)]| {
        diff.top_visible_line(side).is_none_or(|top| {
            let changed = lines.get(same).map(|(line, _)| *line);
            top.path() == first.path()
                && changed.is_none_or(|changed| top.line() <= changed)
        })
    };
    is_first(DiffSide::Original, &old) && is_first(DiffSide::Modified, &new)
}

/// The numbers and the texts of the lines that one side of a file has in the patch.
fn lines_of(
    files: &[DiffFile],
    path: &str,
    side: DiffSide,
) -> Option<Vec<(usize, SharedString)>> {
    let file = files.iter().find(|it| it.path() == path)?;
    let lines = file.source_lines();
    let lines = lines.filter(|(place, _)| place.side() == side);
    let lines = lines.map(|(place, text)| (place.line(), text.clone()));
    Some(lines.collect())
}

impl Render for DiffView {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(tab) = self.tab(cx) else {
            return div().into_any_element();
        };
        if let Some(Loadable::Failed(error)) = self.state.read(cx).active_diff(cx) {
            let state = self.state.clone();
            return failed("retry-diff", error, move |_, _, cx| {
                state.update(cx, WindowState::retry_tab);
            });
        }
        let Some(shown) = self.shown.get(&tab) else {
            return loading(cx);
        };
        let patch = &shown.patch;
        let words = |words: String, cx: &App| {
            div().p_4().child(message(words, cx)).into_any_element()
        };
        let content = match &shown.content {
            Content::Broken(reason) => {
                words(format!("The patch cannot be shown: {reason}"), cx)
            }
            Content::Long(lines) => v_flex()
                .id("long-diff")
                .test_support()
                .p_4()
                .gap_2()
                .items_start()
                .child(message(
                    format!(
                        "The diff has {lines} lines. So long a one holds the window up \
                         for a while."
                    ),
                    cx,
                ))
                .child(
                    Button::new("show-long-diff")
                        .small()
                        .label("Show It Anyway")
                        .tooltip("Show the whole diff, however long it takes")
                        .on_click(cx.listener(|this, _, _, cx| this.show_long(cx))),
                )
                .into_any_element(),
            Content::Diff(..) if patch.text.is_empty() => {
                if patch.left_out.is_empty() {
                        words("It is the same as in the last commit.".into(), cx)
                    } else {
div().into_any_element()
}
            }
            Content::Diff(diff, _) => {
                let this = cx.entity().downgrade();
                Diff::new(diff)
                    // Without it the library multiplies this size by that of the letters of the window.
                    .text_size(cx.theme().mono_font_size)
                    .line_number(true)
                    .syntax_highlight(true)
                    // The name of a single file is already on the tab and in the path above it.
                    .header_visible(tab.path == EditorTab::ALL)
                    .hunk_separator(DiffHunkSeparator::Simple)
                    .change_indicator(DiffChangeIndicator::Bars)
                    .on_line_click(move |position, _, _, cx| {
                        let opened = this
                            .update(cx, |this, cx| this.open_line(position, cx));
                        if let Err(error) = opened {
                            tracing::debug!(%error, "a line of a closed diff");
                        }
                    })
                    .size_full()
                    .into_any_element()
            }
        };
        v_flex()
            .size_full()
            .children(self.left_out(patch, cx))
            .child(div().w_full().flex_1().min_h_0().child(content))
            .into_any_element()
    }
}
