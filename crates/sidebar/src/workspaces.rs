//! The menu of workspaces: the switch between them, and below it what can be done with the list.

use gpui_kit::component::{
    IconName,
    menu::{PopupMenu, PopupMenuItem},
};
use gpui_kit::{App, Context, Entity, SharedString, Window, assets};
use ui::{Field, open_form};
use window::WindowState;
use workspace::Workspace;

/// The items of the switcher. The menu is made when it opens, so it has the list of that time.
pub(crate) fn switcher_menu(
    menu: PopupMenu,
    state: &Entity<WindowState>,
    cx: &App,
) -> PopupMenu {
    let data = state.read(cx);
    let selected = data.workspace.clone();
    let workspaces = data.workspaces(cx).items();
    let menu = workspaces.iter().fold(menu.scrollable(true), |menu, it| {
        let clicked = it.clone();
        let is_selected = selected.as_ref().is_some_and(|shown| shown.id == it.id);
        menu.item(
            item(label(it), state, move |state, cx| {
                state.select_workspace(clicked.clone(), cx);
            })
            .checked(is_selected),
        )
    });
    let menu = if workspaces.is_empty() {
        menu
    } else {
        menu.separator()
    };
    let menu = menu.item(
        item("Add workspace…", state, WindowState::choose_workspace)
            .icon(IconName::Plus),
    );

    let Some(workspace) = selected else {
        return menu;
    };
    let renaming = state.clone();
    let menu = menu.item(
        PopupMenuItem::new(format!("Rename {}…", workspace.name))
            .icon(assets::IconName::Pencil)
            .on_click(move |_, window, cx| {
                rename_workspace(renaming.clone(), window, cx);
            }),
    );
    let moves = [
        ("Move up", IconName::ArrowUp, true),
        ("Move down", IconName::ArrowDown, false),
    ];
    let menu = moves.into_iter().fold(menu, |menu, (label, icon, is_up)| {
        if !data.can_move_workspace(&workspace.id, is_up, cx) {
            return menu;
        }
        let id = workspace.id.clone();
        menu.item(
            item(label, state, move |state, cx| {
                state.move_workspace(id.clone(), is_up, cx);
            })
            .icon(icon),
        )
    });
    let id = workspace.id.clone();
    menu.item(
        item(
            format!("Remove {} from the list", workspace.name),
            state,
            move |state, cx| state.remove_workspace(id.clone(), cx),
        )
        .icon(IconName::Minus),
    )
}

/// The name is up to the user, the path tells two of the same name apart.
fn label(workspace: &Workspace) -> String {
    let missing = if workspace.missing {
        "  ·  missing"
    } else {
        ""
    };
    format!("{}  ·  {}{missing}", workspace.name, workspace.label)
}

fn item(
    label: impl Into<SharedString>,
    state: &Entity<WindowState>,
    act: impl Fn(&mut WindowState, &mut Context<WindowState>) + 'static,
) -> PopupMenuItem {
    let state = state.clone();
    PopupMenuItem::new(label)
        .on_click(move |_, _, cx| state.update(cx, |state, cx| act(state, cx)))
}

/// The form with the name of the selected workspace, the palette opens it too.
pub fn rename_workspace(
    state: Entity<WindowState>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(workspace) = state.read(cx).workspace.clone() else {
        return;
    };
    state.read(cx).note("open form", "rename workspace");
    let field = Field {
        label: "Name",
        placeholder: "",
        value: workspace.name,
    };
    open_form(
        "Rename workspace",
        "Rename",
        vec![field],
        move |mut values, cx| {
            let name = values.pop().unwrap_or_default();
            state.update(cx, |state, cx| {
                state.rename_workspace(workspace.id.clone(), name, cx)
            })
        },
        window,
        cx,
    );
}
