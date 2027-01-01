//! The row over the center and the panel of a thread: the folder that is worked over and the tabs of the
//! threads of the workspace.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Anchor, App, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    Rems, SharedString, StatefulInteractiveElement, Styled, TestSupportExt, Window,
    div, rems,
};
use loadable::Loadable;
use thread::{Thread, ThreadStatus, attention};
use window::WindowState;

use crate::Workbench;
use crate::actions::{NewThread, OpenThreads};
use crate::state_tab::{Look, WIDTH, retry, state_tab};

const HEIGHT: Rems = rems(2.);

impl Workbench {
    /// Scrolls the open thread in sight.
    pub(crate) fn reveal_thread_tab(&mut self, window: &Window, cx: &App) {
        let state = self.state.read(cx);
        let tabs = state.thread_tabs(cx).into_iter();
        let tabs: Vec<_> = tabs.map(|it| it.id.clone()).collect();
        let shown = state.shown_thread().cloned();
        self.thread_strip.reveal(shown, &tabs, window);
    }

    /// `None` when there is nothing to be in the row.
    pub(crate) fn thread_row(
        &self,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let data = self.state.read(cx);
        let has_root = data.workspace.is_some() && data.offers_changes();
        let has_threads = data.offers_threads();
        let theme = cx.theme();
        (has_root || has_threads).then(|| {
            h_flex()
                .id("thread-row")
                .test_support()
                .w_full()
                .h(HEIGHT)
                .flex_shrink_0()
                .bg(theme.tab_bar)
                .border_b_1()
                .border_color(theme.border)
                .when(has_root, |this| {
                    this.child(
                        div().px_1().flex_shrink_0().child(root(&self.state, cx)),
                    )
                })
                .when(has_threads, |this| this.child(self.thread_tabs(cx)))
        })
    }

    /// A tab for each thread of `WindowState::thread_tabs`, and after them the button that finds the others
    /// and that of a new one.
    fn thread_tabs(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let data = self.state.read(cx);
        let tabs = data.thread_tabs(cx).into_iter().map(|thread| {
            let project = data.project_of(thread, cx).map(|it| it.name.clone());
            let is_shown = data.shown_thread() == Some(&thread.id);
            thread_tab(thread, project, is_shown, &self.state, cx).into_any_element()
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
            let act = move |_: &_, _: &mut Window, cx: &mut App| {
                retrying.update(cx, WindowState::retry_threads);
            };
            retry("retry-threads", error, act, cx)
        });

        h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.thread_strip.draw("thread-tabs", "Threads", tabs, cx))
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

fn thread_tab(
    thread: &Thread,
    project: Option<String>,
    is_shown: bool,
    state: &Entity<WindowState>,
    cx: &App,
) -> impl IntoElement + use<> {
    // A thread that works or asks has to be stopped or answered first.
    let can_archive =
        !matches!(thread.status, ThreadStatus::Working | ThreadStatus::Waiting);
    let title = SharedString::from(thread.title.clone());
    let look = Look {
        id: format!("thread-tab-{}", thread.id).into(),
        name: title.clone(),
        trouble: None,
        attention: attention([thread]),
        is_selected: is_shown,
    };
    let project = project.map(SharedString::from);
    let (opening, opened) = (state.clone(), thread.id.clone());
    let (archiving, archived) = (state.clone(), thread.id.clone());

    state_tab(look, cx)
        .when(can_archive, |this| {
            let id = SharedString::from(format!("archive-tab-{}", thread.id));
            // The button has a margin of its own.
            this.pr_1().child(
                Button::new(id)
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
        })
        .tooltip(move |window, cx| {
            let (title, project) = (title.clone(), project.clone());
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
fn root(state: &Entity<WindowState>, cx: &App) -> impl IntoElement + use<> {
    let data = state.read(cx);
    let git = data.git_status(cx);
    let branch = git.map_or("…", git::Status::branch_name).to_string();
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
        // A long branch leaves place for the tabs.
        .max_w(WIDTH)
        .tooltip("Folder of the explorer, search, changes and terminals")
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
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
}
