//! The center of the window: one bar of tabs and below it the contents of the selected one. The
//! first tab is the page (`View`), it cannot be closed, and the arrows back and forward move in it.
//! The files and diffs are after it.

use document::{DocumentState, Trouble};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Icon, Selectable, Sizable,
    badge::Badge,
    button::{Button, ButtonVariants},
    diff::DiffMode,
    h_flex,
    tab::{Tab, TabBar},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Rems,
    Styled, TestSupportExt, Window, div, rems,
};
use ui::message;
use window::{EditorTab, TabKind, View};

use crate::changes::{NextChange, PreviousChange, ShowFileChanges, path_of};
use crate::{Workbench, kept};

/// A longer name is cut on the tab.
const TAB_WIDTH: Rems = rems(13.75);

impl Workbench {
    pub(crate) fn center(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let state = self.state.read(cx);
        let theme = cx.theme();
        let page_tab = Tab::new()
            .label(state.title(cx))
            .prefix(Icon::new(page_icon(&state.view)).xsmall().ml_2());
        let files = state.tabs.iter().enumerate().map(|(ix, tab)| {
            let closing = self.state.clone();
            let icon = match tab.kind {
                TabKind::File => ui::file_icon(&tab.path, cx),
                TabKind::Diff => Icon::new(IconName::FileDiff),
                TabKind::Edit(_) => Icon::new(IconName::FilePen),
                TabKind::Workflow(_) => Icon::new(IconName::Workflow),
            };
            let icon = icon.xsmall();
            let file = state.file_of(tab, cx).map(|it| it.state.clone());
            let file = file.unwrap_or_default();
            let draft = match tab.kind {
                TabKind::Workflow(number) => state.draft(number, cx),
                _ => None,
            };
            let is_unsaved =
                file.is_unsaved || draft.is_some_and(workflow::Draft::is_unsaved);
            // A dot over the icon: the text is not saved.
            let prefix = if is_unsaved {
                div()
                    .id(("unsaved", ix))
                    .test_support()
                    .child(Badge::new().dot().color(theme.primary).child(icon))
                    .into_any_element()
            } else {
                icon.into_any_element()
            };
            let name = format!("{}{}", state.tab_name(tab, cx), disk_mark(&file));
            let spoken = match (is_unsaved, tab.kind) {
                (true, _) => format!("{name}, not saved"),
                (_, TabKind::Edit(_)) => format!("{name}, a change by Claude"),
                _ => name.clone(),
            };
            Tab::new()
                .label(name)
                .aria_label(spoken)
                .prefix(div().ml_2().child(prefix))
                .suffix(
                    Button::new(("close-tab", ix))
                        .ghost()
                        .xsmall()
                        .icon(IconName::X)
                        .tooltip("Close")
                        .mr_1()
                        .on_click(move |_, _, cx| {
                            // A click would select the tab as well.
                            cx.stop_propagation();
                            closing.update(cx, |state, cx| state.close_tab(ix, cx));
                        }),
                )
        });
        let (selecting, file_view) = (self.state.clone(), self.file.clone());
        let tabs = TabBar::new("center-tabs")
            .w_full()
            .flex_shrink_0()
            .max_width(TAB_WIDTH.to_pixels(window.rem_size()))
            // The tab of the page is the first, the indexes of the files are greater by one.
            .selected_index(state.tab.map_or(0, |ix| ix + 1))
            .on_click(move |ix, window, cx| {
                selecting.update(cx, |state, cx| match ix.checked_sub(1) {
                    Some(file) => state.select_tab(file, cx),
                    None => state.select_page_tab(cx),
                });
                // Who clicks on a file wants to write in it, also when it is selected already.
                file_view.update(cx, |file, cx| file.focus(window, cx));
            })
            .child(page_tab)
            .children(files);

        let content = match state.active_tab() {
            Some(tab) => self.file_content(tab, window, cx),
            None => self.page_content(window, cx).into_any_element(),
        };
        v_flex()
            .size_full()
            .min_w_0()
            .child(tabs)
            .child(div().w_full().flex_1().min_h_0().child(content))
    }

    /// The page of the selected place. Its tab says what it shows.
    fn page_content(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let content = match &self.state.read(cx).view {
            View::Overview => kept(&self.overview, window),
            View::Project => kept(&self.project, window),
            View::Page { .. } => self.page.draw(&self.state, cx),
            View::Workflow(_) => kept(&self.workflow, window),
            // The problems of the run come from any thread and tell nobody.
            View::Problems => self.problems.clone().into_any_element(),
            View::Settings => kept(&self.settings, window),
        };
        div()
            .id("page-tab")
            .test_support()
            .size_full()
            .overflow_hidden()
            .p_4()
            .child(content)
    }

    fn file_content(
        &self,
        tab: &EditorTab,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let content = match tab.kind {
            TabKind::File => kept(&self.file, window),
            TabKind::Diff | TabKind::Edit(_) => kept(&self.diff, window),
            // It is no file, so it has no path above it.
            TabKind::Workflow(_) => {
                let editor = kept(&self.workflow_editor, window);
                return div().size_full().p_4().child(editor).into_any_element();
            }
        };
        v_flex()
            .size_full()
            .child(self.path_bar(tab, cx))
            .child(div().w_full().flex_1().min_h_0().child(content))
            .into_any_element()
    }

    /// The path of a file by folders, for a diff the switch of its layout too.
    fn path_bar(
        &self,
        tab: &EditorTab,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let parts = path_of(tab).trim_start_matches('/').split('/');
        let parts: Vec<_> = parts.collect();
        let last = parts.len() - 1;
        let path = parts.into_iter().enumerate().map(|(ix, part)| {
            h_flex()
                .gap_1()
                .when(ix == last, |this| this.text_color(theme.foreground))
                .child(part.to_string())
                .when(ix < last, |this| {
                    this.child(Icon::new(IconName::ChevronRight).xsmall())
                })
        });
        let mode = self.diff.read(cx).mode();
        let choice = |id: &'static str, label: &'static str, wanted: DiffMode| {
            Button::new(id)
                .ghost()
                .xsmall()
                .label(label)
                .selected(mode == wanted)
                .tooltip(match wanted {
                    DiffMode::Split => "The old and the new file side by side",
                    _ => "One column, removed lines over the added ones",
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.diff.update(cx, |diff, cx| diff.set_mode(wanted, cx));
                }))
        };
        let step = |id: &'static str, icon, does: &'static str, is_next: bool| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(does)
                .on_click(move |_, window, cx| {
                    if is_next {
                        window.dispatch_action(Box::new(NextChange), cx);
                    } else {
                        window.dispatch_action(Box::new(PreviousChange), cx);
                    }
                })
        };
        let steps = h_flex()
            .gap_0p5()
            .child(step(
                "previous-change",
                IconName::ArrowUp,
                "Go to the previous change",
                false,
            ))
            .child(step(
                "next-change",
                IconName::ArrowDown,
                "Go to the next change",
                true,
            ));
        let file = self.state.read(cx).file_of(tab, cx);
        let has_changes = file.is_some_and(|it| it.state.has_changes);

        h_flex()
            .w_full()
            .h_7()
            .flex_shrink_0()
            .justify_between()
            .gap_2()
            .px_3()
            .text_xs()
            .text_color(theme.muted_foreground)
            .border_b_1()
            .border_color(theme.border)
            .child(h_flex().min_w_0().gap_1().overflow_hidden().children(path))
            .when(tab.kind.is_diff(), |this| {
                this.child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_0p5()
                        .children(self.ways_from_edit(cx))
                        .child(message(
                            match tab.kind {
                                TabKind::Edit(_) => "by Claude",
                                _ => "vs. HEAD",
                            },
                            cx,
                        ))
                        .child(steps)
                        .child(choice("diff-split", "Split", DiffMode::Split))
                        .child(choice("diff-unified", "Unified", DiffMode::Unified)),
                )
            })
            .when(has_changes, |this| {
                this.child(
                    Button::new("file-changes")
                        .ghost()
                        .xsmall()
                        .icon(IconName::FileDiff)
                        .tooltip("Show what is changed since the last commit")
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(ShowFileChanges), cx);
                        }),
                )
            })
    }
}

impl Workbench {
    /// From an edit of Claude to its file as it is now. One that is gone has none of them.
    fn ways_from_edit(&self, cx: &Context<Self>) -> Vec<Button> {
        let state = self.state.read(cx);
        let Some(path) = state.file_of_edit(cx).map(str::to_string) else {
            return Vec::new();
        };
        let opening = self.state.clone();
        let file = Button::new("open-edited-file")
            .ghost()
            .xsmall()
            .icon(IconName::File)
            .tooltip("Open the file as it is now")
            .on_click(move |_, _, cx| {
                let path = path.clone();
                opening.update(cx, |state, cx| {
                    state.open_file_of_diff(path, None, cx);
                });
            });
        let comparing = self.state.clone();
        let diff = state.is_edited_file_changed(cx).then(|| {
            Button::new("diff-of-edited-file")
                .ghost()
                .xsmall()
                .icon(IconName::FileDiff)
                .tooltip(
                    "Show all that is changed in the file since the last commit",
                )
                .on_click(move |_, _, cx| {
                    comparing.update(cx, window::WindowState::open_diff_of_edit);
                })
        });
        [file].into_iter().chain(diff).collect()
    }
}

/// What follows the name of a file: that the disk has something else than the tab.
fn disk_mark(state: &DocumentState) -> &'static str {
    match state.trouble {
        Some(Trouble::Gone) => " (deleted)",
        Some(Trouble::Changed | Trouble::Unreadable(_)) => " (conflict)",
        Some(Trouble::Broken(_)) => " (not whole)",
        None => "",
    }
}

fn page_icon(view: &View) -> IconName {
    match view {
        View::Overview => IconName::LayoutDashboard,
        View::Project => IconName::Layers,
        View::Page { .. } => IconName::BookOpen,
        View::Workflow(_) => IconName::Workflow,
        View::Problems => IconName::TriangleAlert,
        View::Settings => IconName::Settings,
    }
}
