//! The single items of the menu: projects, worktrees, runs and rows in place of them.

use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable, h_flex, sidebar::SidebarMenuItem,
};
use project::Project;
use std::error::Error;
use thread::ThreadStatus;
use thread_view::thread_icon;
use window::{View, WindowState};
use workflow::{Run, State};
use worktree::Worktree;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, Context, Entity, ParentElement, SharedString, Styled, assets, div,
};
use loadable::Loadable;

/// An item that calls a method of the state when it is clicked.
pub fn action(
    item: SidebarMenuItem,
    state: &Entity<WindowState>,
    act: impl Fn(&mut WindowState, &mut Context<WindowState>) + 'static,
) -> SidebarMenuItem {
    let state = state.clone();
    item.on_click(move |_, _, cx| state.update(cx, |state, cx| act(state, cx)))
}

/// The selected item has a frame around it.
pub fn active(item: SidebarMenuItem, is_active: bool, cx: &App) -> SidebarMenuItem {
    item.active(is_active).when(is_active, |this| {
        this.border_1().border_color(cx.theme().foreground)
    })
}

/// A row in place of a list that is not there. A click tries again after a failure.
pub fn placeholder<T, E: Error>(
    data: &Loadable<Vec<T>, E>,
    retry: (
        &'static str,
        fn(&mut WindowState, &mut Context<WindowState>),
    ),
    empty: &'static str,
    state: &Entity<WindowState>,
    cx: &App,
) -> Option<SidebarMenuItem> {
    match data {
        Loadable::Loading => Some(SidebarMenuItem::new("Loading…").disable(true)),
        Loadable::Failed(error) => {
            let (id, retry) = retry;
            let item = SidebarMenuItem::new(format!("{error}, click to retry"))
                .id(id)
                .icon(
                    Icon::new(IconName::TriangleAlert).text_color(cx.theme().danger),
                );
            Some(action(item, state, retry))
        }
        Loadable::Ready(items) if items.is_empty() => {
            Some(SidebarMenuItem::new(empty).disable(true))
        }
        Loadable::Ready(_) => None,
    }
}

/// A worktree and the state of its main thread, a click opens it in the panel on the right.
pub(crate) fn worktree_item(
    worktree: &Worktree,
    state: &Entity<WindowState>,
    cx: &App,
) -> SidebarMenuItem {
    let data = state.read(cx);
    let thread = data.main_thread_of(worktree, cx);
    let is_active = thread.is_some_and(|it| data.shown_thread() == Some(&it.id));
    let status = thread.map(|it| it.status);
    let is_missing = worktree.missing;
    let id = worktree.id.clone();

    let item = SidebarMenuItem::new(worktree.name.clone())
        .id(SharedString::from(id.to_string()))
        .icon(assets::IconName::GitBranch)
        .suffix(move |_, cx| {
            h_flex()
                .gap_2()
                .when(is_missing, |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().warning)
                            .child("missing"),
                    )
                })
                // There is no need to tell about rest.
                .children(
                    status
                        .filter(|status| *status != ThreadStatus::Idle)
                        .map(|status| thread_icon(status, cx).small()),
                )
        });
    let item = action(item, state, move |state, cx| {
        state.open_worktree(id.clone(), cx);
    });
    active(item, is_active, cx)
}

/// A project and how many of its threads wait for the user.
pub(crate) fn project_item(
    project: &Project,
    state: &Entity<WindowState>,
    cx: &App,
) -> SidebarMenuItem {
    let id = project.id.clone();
    let waiting = state.read(cx).waiting_in(&id, cx);
    let running = state.read(cx).running_run(cx);
    let is_running = running.is_some_and(|run| run.project == id);

    let icon = Icon::new(assets::IconName::Layers)
        .when(is_running, |icon| icon.text_color(cx.theme().info));
    let item = SidebarMenuItem::new(project.name.clone())
        .id(SharedString::from(id.to_string()))
        .icon(icon)
        .suffix(move |_, cx| {
            h_flex()
                .gap_1()
                .when(waiting > 0, |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().warning)
                            .child(format!("{waiting} waiting")),
                    )
                })
                .child(
                    Icon::new(IconName::ChevronRight)
                        .size_4()
                        .text_color(cx.theme().muted_foreground),
                )
        });
    action(item, state, move |state, cx| {
        state.open_project(id.clone(), cx);
    })
}

pub(crate) fn run_item(
    run: &Run,
    state: &Entity<WindowState>,
    cx: &App,
) -> SidebarMenuItem {
    let theme = cx.theme();
    let color = match run.state {
        State::Running | State::Waiting => theme.info,
        State::Done => theme.success,
        State::Failed => theme.danger,
        State::Cancelled => theme.warning,
    };
    let id = run.id.clone();
    let is_open = matches!(state.read(cx).view, View::Workflow(_))
        && state.read(cx).open_run_id(cx) == Some(&id);
    let ago = ui::ago(run.started);
    let item = SidebarMenuItem::new(run.workflow.name.clone())
        .id(SharedString::from(id.to_string()))
        .icon(Icon::new(assets::IconName::Workflow).text_color(color))
        .suffix(move |_, cx| {
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(ago.clone())
        });
    let item = action(item, state, move |state, cx| state.open_run(id.clone(), cx));
    active(item, is_open, cx)
}
