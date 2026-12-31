//! The status bar: on the left the switch of the bottom panel, the branch and the errors, in the
//! middle the tabs of threads and the button of a new one, on the right the cursor, the indent,
//! the line ending and the language of the open file.

use document::LineEnding;
use document_view::FileStatus;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Selectable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
    spinner::Spinner,
    status_bar::StatusBar,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Entity, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, Role, SharedString, StatefulInteractiveElement, Styled,
    TestSupportExt, div, px,
};
use language::{LANGUAGES, Language};
use loadable::Loadable;
use lsp::ServerWork;
use thread::{Thread, ThreadStatus};
use window::{TabKind, WindowState};

use crate::Workbench;
use crate::actions::{NewThread, OpenThreads, ShowProblems, ToggleBottom};

/// The height of the bar. The tabs of threads take all of it, so that the mark of the state lies on
/// the bottom edge.
const HEIGHT: Pixels = px(28.);
const TAB_HEIGHT: Pixels = px(27.);

/// A longer name of a thread is cut on the tab, the tooltip has it whole.
const TAB_WIDTH: Pixels = px(190.);

/// A longer text of what a language server is at is cut, or the tabs of threads would move.
const WORK_WIDTH: Pixels = px(220.);

/// How thick the mark of the state on the bottom edge of a tab is.
const MARK: Pixels = px(2.);

impl Workbench {
    pub(crate) fn status_bar(
        &self,
        file: Option<FileStatus>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let data = self.state.read(cx);
        let bottom = Button::new("toggle-bottom")
            .ghost()
            .xsmall()
            .icon(IconName::PanelBottom)
            .selected(data.is_bottom_seen(cx))
            .tooltip("Terminal")
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(ToggleBottom), cx);
            });

        StatusBar::new()
            .h(HEIGHT)
            .py_0()
            .when(data.offers_terminals(), |bar| bar.left(bottom))
            .when(data.offers_changes(), |bar| bar.left(root(&self.state, cx)))
            .left(problems(&self.state, cx))
            .when_some(data.server_works(cx).first(), |bar, work| {
                bar.left(server_work(work, data.server_works(cx).len(), cx))
            })
            .when(data.offers_threads(), |bar| bar.child(self.thread_tabs(cx)))
            .map(|bar| match (file, data.active_tab().map(|tab| tab.kind)) {
                (Some(file), Some(TabKind::File)) => bar
                    .right(words(
                        "cursor",
                        format!("Ln {}, Col {}", file.line, file.column),
                    ))
                    .right(words("indent", file.indent.clone()))
                    .right(line_ending(&file, &self.state))
                    .right(language_of(&file, &self.state)),
                (_, Some(TabKind::Diff)) => bar.right("Diff vs. HEAD"),
                (_, Some(TabKind::Edit(_))) => bar.right("Change by Claude"),
                // A page has neither a cursor nor a language.
                _ => bar,
            })
    }

    /// A tab for each thread of `Data::thread_tabs`, and after them the button that finds the others
    /// and that of a new one. When they do not fit, the bar scrolls and `Workbench` shows the open one in it.
    fn thread_tabs(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let data = self.state.read(cx);
        let theme = cx.theme();
        let tabs = data.thread_tabs(cx).into_iter().map(|thread| {
            let project = data.project_of(thread, cx).map(|it| it.name.clone());
            let is_shown = data.shown_thread() == Some(&thread.id);
            thread_tab(thread, project, is_shown, &self.state, cx)
        });
        let hidden = data.threads().map_or(0, |it| it.read(cx).without_tab());
        let others = (hidden > 0).then(|| {
            Button::new("other-threads")
                .ghost()
                .xsmall()
                .label(format!("+{hidden}"))
                .tooltip("Find one of the older threads")
                .ml_1()
                .flex_shrink_0()
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(OpenThreads), cx);
                })
        });
        let retrying = self.state.clone();
        let failed = data.thread_list(cx).and_then(Loadable::error).map(|error| {
            h_flex()
                .id("retry-threads")
                .test_support()
                .flex_shrink_0()
                .gap_1()
                .px_2()
                .cursor_pointer()
                .text_color(theme.danger)
                .child(Icon::new(IconName::TriangleAlert).xsmall())
                .child(format!("{error}, click to retry"))
                .on_click(move |_, _, cx| {
                    retrying.update(cx, WindowState::retry_threads);
                })
        });

        h_flex()
            .flex_1()
            .min_w_0()
            .h(TAB_HEIGHT)
            .child(
                // The line on the left is on the wrapper. On the scrolled bar it would shift by its
                // width the tab that the bar is to show whole.
                h_flex()
                    .h_full()
                    .min_w_0()
                    .border_l_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .id("thread-tabs")
                            .test_support()
                            .h_full()
                            .min_w_0()
                            .overflow_x_scroll()
                            .track_scroll(&self.thread_scroll)
                            .children(tabs),
                    ),
            )
            .children(failed)
            .children(others)
            .child(
                Button::new("new-thread")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Plus)
                    .tooltip("New thread")
                    .mx_1()
                    .flex_shrink_0()
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(NewThread), cx);
                    }),
            )
    }
}

/// What a language server is at, without anything that moves by itself. More works are only counted.
fn server_work(
    work: &ServerWork,
    count: usize,
    cx: &App,
) -> impl IntoElement + use<> {
    let mut text = work.title.clone();
    if let Some(percent) = work.percent {
        text = format!("{text} {percent} %");
    }
    if let Some(message) = &work.message {
        text = format!("{text} {message}");
    }
    if count > 1 {
        text = format!("{text} (+{})", count - 1);
    }
    let whole = SharedString::from(text);
    let tip = format!("A language server is at work: {whole}");
    div()
        .id("server-work")
        .test_support()
        .role(Role::Label)
        .aria_label(whole.clone())
        .max_w(WORK_WIDTH)
        .truncate()
        .text_color(cx.theme().muted_foreground)
        .child(whole)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
}

/// A plain text of the bar, which a screen reader finds too.
fn words(id: &'static str, text: String) -> impl IntoElement {
    let label = text.clone();
    let place = div().id(id).test_support().role(Role::Label);
    place.aria_label(label).child(text)
}

/// How the lines of the open file end, and a menu that changes it.
fn line_ending(file: &FileStatus, state: &Entity<WindowState>) -> impl IntoElement {
    let name = |ending| match ending {
        LineEnding::Lf => "LF",
        LineEnding::Crlf => "CRLF",
        LineEnding::Mixed => "LF and CRLF",
    };
    let (now, state) = (file.ending, state.clone());
    Button::new("line-ending")
        .ghost()
        .xsmall()
        .label(name(now))
        .disabled(file.is_read_only)
        .tooltip("Change how the lines of the file end")
        .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
            let endings = [LineEnding::Lf, LineEnding::Crlf];
            endings.into_iter().fold(menu, |menu, ending| {
                let state = state.clone();
                let item = PopupMenuItem::new(name(ending)).checked(ending == now);
                menu.item(item.on_click(move |_, _, cx| {
                    state.update(cx, |it, cx| it.set_line_ending(ending, cx));
                }))
            })
        })
}

/// The language of the open file, and a menu with all of them.
fn language_of(file: &FileStatus, state: &Entity<WindowState>) -> impl IntoElement {
    let (now, state) = (file.language, state.clone());
    Button::new("language")
        .ghost()
        .xsmall()
        .label(now.name)
        .tooltip("Choose the language of the file")
        .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
            let all = std::iter::once(Language::PLAIN).chain(LANGUAGES);
            all.fold(menu.scrollable(true), |menu, language| {
                let state = state.clone();
                let item = PopupMenuItem::new(language.name);
                let item = item.checked(language == now);
                menu.item(item.on_click(move |_, _, cx| {
                    state.update(cx, |it, cx| it.set_language(language, cx));
                }))
            })
        })
}

/// The tab of a thread. Its state is seen without reading: a spinner at work, on the bottom edge
/// yellow waits for the user, red is an error and faint green "finished while you were not
/// looking".
fn thread_tab(
    thread: &Thread,
    project: Option<String>,
    is_shown: bool,
    state: &Entity<WindowState>,
    cx: &App,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let mark = match thread.status {
        ThreadStatus::Waiting => Some(theme.warning),
        ThreadStatus::Failed => Some(theme.danger),
        ThreadStatus::Idle if thread.unread => Some(theme.success.opacity(0.45)),
        ThreadStatus::Idle | ThreadStatus::Working => None,
    };
    let is_working = thread.status == ThreadStatus::Working;
    // A thread that works or asks has to be stopped or answered first.
    let can_archive =
        !matches!(thread.status, ThreadStatus::Working | ThreadStatus::Waiting);
    let title = SharedString::from(thread.title.clone());
    let (tip_title, tip_project) = (title.clone(), project.map(SharedString::from));
    let (opening, opened) = (state.clone(), thread.id.clone());
    let (archiving, archived) = (state.clone(), thread.id.clone());

    h_flex()
        .id(SharedString::from(format!("thread-tab-{}", thread.id)))
        .test_support()
        .relative()
        .flex_shrink_0()
        .h_full()
        .max_w(TAB_WIDTH)
        .gap_1p5()
        .pl_2()
        .pr_1()
        .border_r_1()
        .border_color(theme.border)
        .cursor_pointer()
        .hover(|this| this.bg(theme.secondary_hover))
        .when(is_shown, |this| {
            this.bg(theme.background).text_color(theme.foreground)
        })
        .when(is_working, |this| {
            this.child(div().flex_shrink_0().child(Spinner::new().xsmall()))
        })
        .child(div().min_w_0().truncate().child(title))
        .map(|this| {
            if can_archive {
                this.child(
                    Button::new(SharedString::from(format!(
                        "archive-tab-{}",
                        thread.id
                    )))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Archive)
                    .tooltip("Archive the thread")
                    .flex_shrink_0()
                    .on_click(move |_, _, cx| {
                        // A click would open the thread as well.
                        cx.stop_propagation();
                        let threads = archiving.read(cx).threads().cloned();
                        if let Some(threads) = threads {
                            threads.update(cx, |it, cx| {
                                it.put_away(archived.clone(), true, cx);
                            });
                        }
                    }),
                )
            } else {
                // Without the button the name has the same margin on the right as on the left.
                this.pr_2()
            }
        })
        .children(mark.map(|color| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(MARK)
                .bg(color)
        }))
        .tooltip(move |window, cx| {
            let (title, project) = (tip_title.clone(), tip_project.clone());
            Tooltip::element(move |_, cx| {
                v_flex().child(title.clone()).children(project.clone().map(
                    |project| {
                        div().text_color(cx.theme().muted_foreground).child(project)
                    },
                ))
            })
            .build(window, cx)
        })
        .on_click(move |_, _, cx| {
            opening.update(cx, |state, cx| state.toggle_thread(opened.clone(), cx));
        })
}

/// The branch of the folder the tools work over. The menu switches to another worktree, without
/// worktrees there is nothing to choose.
fn root(state: &Entity<WindowState>, cx: &App) -> AnyElement {
    let data = state.read(cx);
    let git = data.git_status(cx);
    let branch = git.map_or("…", git::Status::branch_name).to_string();
    if data.workspace.is_none() {
        return h_flex()
            .id("branch")
            .test_support()
            .gap_1()
            .px_1()
            .child(Icon::new(IconName::GitBranch).xsmall())
            .child(branch)
            .into_any_element();
    }
    let selected = data.root.clone();
    let worktrees: Vec<_> = data
        .worktrees(cx)
        .items()
        .iter()
        .filter(|it| !it.missing)
        .map(|it| (it.id.clone(), it.name.clone()))
        .collect();
    let entity = state.clone();

    Button::new("root")
        .ghost()
        .xsmall()
        .icon(IconName::GitBranch)
        .label(branch)
        .tooltip("Folder of the explorer, search, changes and terminals")
        .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
            let main = entity.clone();
            let menu = menu.scrollable(true).item(
                PopupMenuItem::new("Main folder")
                    .checked(selected.is_none())
                    .on_click(move |_, _, cx| {
                        main.update(cx, |state, cx| state.select_root(None, cx));
                    }),
            );
            worktrees.iter().fold(menu, |menu, (id, name)| {
                let (state, clicked) = (entity.clone(), id.clone());
                menu.item(
                    PopupMenuItem::new(name.clone())
                        .checked(selected.as_ref() == Some(id))
                        .on_click(move |_, _, cx| {
                            state.update(cx, |state, cx| {
                                state.select_root(Some(clicked.clone()), cx);
                            });
                        }),
                )
            })
        })
        .into_any_element()
}

/// The errors and warnings in the code, and with them the problems of the application itself. All
/// of it opens Problems. Without a language server only the application is left, and then it is
/// there without a problem too.
fn problems(state: &Entity<WindowState>, cx: &App) -> impl IntoElement + use<> {
    let data = state.read(cx);
    let theme = cx.theme();
    let (errors, warnings) = data
        .code_problems(cx)
        .map_or((0, 0), |it| (it.errors, it.warnings));
    let of_app = data.diagnostics().problems().len();
    let has_code = data.offers_servers();
    let count = |icon: IconName, count: usize, color: Hsla| {
        h_flex()
            .gap_1()
            .when(count > 0, |this| this.text_color(color))
            .child(Icon::new(icon).xsmall())
            .child(count.to_string())
    };

    h_flex()
        .id("problems")
        .test_support()
        .gap_2()
        .px_1()
        .rounded(theme.radius)
        .cursor_pointer()
        .hover(|this| this.bg(theme.secondary_hover))
        .when(has_code, |this| {
            this.child(count(IconName::CircleX, errors, theme.danger))
                .child(count(IconName::TriangleAlert, warnings, theme.warning))
        })
        .when(of_app > 0 || !has_code, |this| {
            this.child(count(IconName::Bug, of_app, theme.danger))
        })
        .tooltip(|window, cx| Tooltip::new("Show the problems").build(window, cx))
        .on_click(|_, window, cx| window.dispatch_action(Box::new(ShowProblems), cx))
}
