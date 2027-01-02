//! The row over the center and the panel of a thread: the branch of its folder and the tabs of the
//! threads of the workspace.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Icon, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Rems, SharedString, StatefulInteractiveElement, Styled,
    TestSupportExt, Window, div, rems,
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
        let has_branch = data.workspace.is_some() && data.offers_changes();
        let has_threads = data.offers_threads();
        let theme = cx.theme();
        (has_branch || has_threads).then(|| {
            h_flex()
                .id("thread-row")
                .test_support()
                .w_full()
                .h(HEIGHT)
                .flex_shrink_0()
                .bg(theme.tab_bar)
                .border_b_1()
                .border_color(theme.border)
                .when(has_branch, |this| this.child(branch(data, cx)))
                .when(has_threads, |this| this.child(self.thread_tabs(cx)))
        })
    }

    /// A tab for each thread of `WindowState::thread_tabs`, and after them the button that finds the others
    /// and that of a new one.
    fn thread_tabs(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let data = self.state.read(cx);
        let tabs = data.thread_tabs(cx).into_iter().map(|thread| {
            let is_shown = data.shown_thread() == Some(&thread.id);
            thread_tab(thread, is_shown, &self.state, cx).into_any_element()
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
            .child(new_thread(&self.state, cx))
    }
}

/// With more profiles the user says under which one the thread is to be.
fn new_thread(state: &Entity<WindowState>, cx: &App) -> AnyElement {
    let threads = state.read(cx).threads().map(|it| it.read(cx));
    let profiles = threads.map_or(&[][..], |it| it.profiles().items());
    let has_more = profiles.len() > 1;
    let button = Button::new("new-thread")
        .ghost()
        .xsmall()
        .icon(IconName::Plus)
        .mx_1()
        .flex_shrink_0()
        .tooltip(if has_more {
            "New thread of a profile"
        } else {
            "New thread"
        });
    if !has_more {
        return button
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(NewThread), cx);
            })
            .into_any_element();
    }
    let (state, profiles) = (state.clone(), profiles.to_vec());
    button
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let menu = menu.scrollable(true);
            profiles
                .iter()
                .enumerate()
                .fold(menu, |menu, (at, profile)| {
                    let (state, id) = (state.clone(), profile.id.clone());
                    let item = PopupMenuItem::new(profile.name.clone());
                    // The key makes one of the first profile.
                    let item = if at == 0 {
                        item.action(Box::new(NewThread))
                    } else {
                        item
                    };
                    menu.item(item.on_click(move |_, _, cx| {
                        state.update(cx, |state, cx| {
                            state.create_thread_of(&id, cx);
                        });
                    }))
                })
        })
        .into_any_element()
}

fn thread_tab(
    thread: &Thread,
    is_shown: bool,
    state: &Entity<WindowState>,
    cx: &App,
) -> impl IntoElement + use<> {
    // A thread that works or asks has to be stopped or answered first.
    let can_archive =
        !matches!(thread.status, ThreadStatus::Working | ThreadStatus::Waiting);
    let title = SharedString::from(thread.title.clone());
    let threads = state.read(cx).threads().map(|it| it.read(cx));
    let profile = threads.and_then(|it| it.profile_of(thread));
    let tip = profile.map_or_else(
        || title.clone(),
        |profile| format!("{title} – {profile}").into(),
    );
    let look = Look {
        id: format!("thread-tab-{}", thread.id).into(),
        name: title,
        icon: None,
        trouble: None,
        attention: attention([thread]),
        is_selected: is_shown,
    };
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
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(move |_, _, cx| {
            opening.update(cx, |state, cx| state.toggle_thread(opened.clone(), cx));
        })
}

/// The branch of the folder that is worked in. Another one is in a workspace of its own.
fn branch(data: &WindowState, cx: &App) -> impl IntoElement + use<> {
    let git = data.git_status(cx);
    let branch = git.map_or("…", git::Status::branch_name).to_string();
    let branch = SharedString::from(branch);
    let tip = branch.clone();
    h_flex()
        .id("branch")
        .test_support()
        .flex_shrink_0()
        // A long branch leaves place for the tabs.
        .max_w(WIDTH)
        .gap_1()
        .px_2()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(IconName::GitBranch).xsmall().flex_shrink_0())
        .child(div().min_w_0().truncate().child(branch))
        .tooltip(move |window, cx| {
            Tooltip::new(format!("The branch {tip}")).build(window, cx)
        })
}
