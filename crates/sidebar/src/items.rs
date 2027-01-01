//! The single items of the menus: a project and a row in place of a list.

use std::error::Error;

use gpui_kit::component::{ActiveTheme, Icon, IconName, sidebar::SidebarMenuItem};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, Context, Entity, ParentElement, SharedString, Styled, assets, div,
};
use loadable::Loadable;
use project::Project;
use window::{View, WindowState};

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

/// A project and how many of its threads wait for the user.
pub(crate) fn project_item(
    project: &Project,
    state: &Entity<WindowState>,
    cx: &App,
) -> SidebarMenuItem {
    let id = project.id.clone();
    let data = state.read(cx);
    let waiting = data.waiting_in(&id, cx);
    let running = data.running_run(cx);
    let is_running = running.is_some_and(|run| run.project == id);
    let is_open = data.view == View::Project && data.project.as_ref() == Some(&id);

    let icon = Icon::new(assets::IconName::Layers)
        .when(is_running, |icon| icon.text_color(cx.theme().info));
    let item = SidebarMenuItem::new(project.name.clone())
        .id(SharedString::from(id.to_string()))
        .icon(icon)
        .suffix(move |_, cx| {
            div()
                .text_xs()
                .text_color(cx.theme().warning)
                .when(waiting > 0, |this| this.child(format!("{waiting} waiting")))
        });
    let item = action(item, state, move |state, cx| {
        state.open_project(id.clone(), cx);
    });
    active(item, is_open, cx)
}
