//! The section with the projects in the tree of pages: its buttons, its rows and what can be done with one.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Selectable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{PopupMenu, PopupMenuItem},
};
use gpui_kit::{App, Entity, IntoElement, ParentElement, Styled};
use loadable::Loadable;
use project::Project;
use window::WindowState;

use crate::SidebarPanel;
use crate::projects::{archive_project, edit_project, new_project};
use crate::sources::{folder_of, project_of};
use crate::tree_panel::{Node, NodeIcon, Section};

/// The projects that are in the tree, only the archived ones when `is_archive`.
pub(crate) fn section(
    state: &Entity<WindowState>,
    panel: &Entity<SidebarPanel>,
    is_archive: bool,
    cx: &App,
) -> Section {
    let list = state.read(cx).projects(cx);
    let projects = list.items().iter().filter(|it| it.archived == is_archive);
    let folders: Vec<_> = projects
        .map(|it| Node {
            id: folder_of(&it.id),
            title: it.name.clone(),
            from: None,
            // A folder has the arrow there.
            icon: NodeIcon::OfFile,
            is_folder: true,
        })
        .collect();
    let instead = match list {
        Loadable::Loading => Some(Ok("Loading…")),
        Loadable::Failed(error) => Some(Err(error.to_string())),
        Loadable::Ready(_) if !folders.is_empty() => None,
        Loadable::Ready(_) if is_archive => Some(Ok("No archived projects")),
        Loadable::Ready(_) => Some(Ok("No projects")),
    };
    let (creating, of_menu) = (state.clone(), state.clone());
    let panel = panel.clone();
    Section {
        title: "Projects",
        buttons: Rc::new(move |_, _| {
            buttons(&creating, &panel, is_archive).into_any_element()
        }),
        menu: Rc::new(move |folder, menu, _, cx| {
            let project = project_of(folder);
            let project =
                project.and_then(|it| of_menu.read(cx).find_project(&it, cx));
            match project.cloned() {
                Some(project) => project_menu(menu, &project, &of_menu),
                None => menu,
            }
        }),
        folders,
        instead,
    }
}

fn buttons(
    state: &Entity<WindowState>,
    panel: &Entity<SidebarPanel>,
    is_archive: bool,
) -> impl IntoElement {
    let (state, panel) = (state.clone(), panel.clone());
    h_flex()
        .gap_1()
        .child(
            Button::new("archived-projects")
                .ghost()
                .xsmall()
                .icon(IconName::Archive)
                .selected(is_archive)
                .tooltip(if is_archive {
                    "Hide archived"
                } else {
                    "Show archived"
                })
                .on_click(move |_, _, cx| {
                    panel.update(cx, SidebarPanel::toggle_archive);
                }),
        )
        .child(
            Button::new("new-project")
                .ghost()
                .xsmall()
                .icon(IconName::Plus)
                .tooltip("New project")
                .on_click(move |_, window, cx| {
                    new_project(state.clone(), window, cx);
                }),
        )
}

fn project_menu(
    menu: PopupMenu,
    project: &Project,
    state: &Entity<WindowState>,
) -> PopupMenu {
    let (editing, edited) = (state.clone(), project.clone());
    let (archiving, archived) = (state.clone(), project.clone());
    let (label, icon) = if project.archived {
        ("Take back from the archive", IconName::ArchiveRestore)
    } else {
        ("Archive…", IconName::Archive)
    };
    menu.item(
        PopupMenuItem::new("Rename and describe…")
            .icon(IconName::Pencil)
            .on_click(move |_, window, cx| {
                edit_project(editing.clone(), edited.clone(), window, cx);
            }),
    )
    .item(PopupMenuItem::new(label).icon(icon).on_click(
        move |_, window, cx| {
            archive_project(archiving.clone(), archived.clone(), window, cx);
        },
    ))
}
