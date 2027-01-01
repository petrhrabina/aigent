//! The tabs of workspaces in the title bar, each with the state of its threads, and what can be done with one.
//! A worktree is one of them, right after its repository.

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    tooltip::Tooltip,
};
use gpui_kit::{
    Anchor, App, Context, Entity, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, rems,
};
use loadable::Loadable;
use ui::{Field, open_form};
use window::WindowState;
use workspace::Workspace;

use crate::Workbench;
use crate::actions::{AddWorkspace, NewWorktree};
use crate::state_tab::{Look, retry, state_tab};

impl Workbench {
    /// Scrolls the selected workspace in sight.
    pub(crate) fn reveal_workspace_tab(&mut self, window: &Window, cx: &App) {
        let state = self.state.read(cx);
        let tabs = state.workspaces(cx).items().iter();
        let tabs: Vec<_> = tabs.map(|it| it.id.clone()).collect();
        let selected = state.workspace.as_ref().map(|it| it.id.clone());
        self.workspace_strip.reveal(selected, &tabs, window);
    }

    /// A tab for each workspace, in the order of the user, and the button that adds one.
    pub(crate) fn workspace_tabs(
        &self,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let data = self.state.read(cx);
        let workspaces = data.workspaces(cx);
        // The one that is worked over does not go away with a list that cannot be read.
        let shown = match (workspaces, &data.workspace) {
            (Loadable::Ready(all), _) => all.as_slice(),
            (_, Some(selected)) => std::slice::from_ref(selected),
            (_, None) => &[],
        };
        let tabs = shown
            .iter()
            .map(|it| workspace_tab(it, &self.state, cx).into_any_element());
        let adding = self.state.clone();
        let retrying = self.state.clone();
        let failed = workspaces.error().map(|error| {
            let act = move |_: &_, _: &mut Window, cx: &mut App| {
                retrying.update(cx, WindowState::retry_workspaces);
            };
            retry("retry-workspace-tabs", error, act, cx)
        });

        h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.workspace_strip.draw(
                "workspace-tabs",
                "Workspaces",
                tabs,
                cx,
            ))
            .children(failed)
            .child(
                Button::new("add-workspace")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Plus)
                    .tooltip("Add a workspace")
                    .mx_1()
                    .flex_shrink_0()
                    .dropdown_menu_with_anchor(
                        Anchor::TopLeft,
                        move |menu, _, cx| add_menu(menu, &adding, cx),
                    ),
            )
            // Something to move the window by stays also when the tabs do not fit.
            .child(div().flex_1().min_w(rems(1.5)).h_full())
    }
}

/// What can be added: any folder, and a worktree of the repository in sight, a new one or one that is not
/// open.
fn add_menu(menu: PopupMenu, state: &Entity<WindowState>, cx: &App) -> PopupMenu {
    let menu = menu.scrollable(true).item(
        PopupMenuItem::new("Open folder…")
            .icon(IconName::FolderPlus)
            .action(Box::new(AddWorkspace)),
    );
    let data = state.read(cx);
    if !data.offers_worktrees(cx) {
        return menu;
    }
    let menu = menu.item(
        PopupMenuItem::new("New worktree…")
            .icon(IconName::GitBranchPlus)
            .action(Box::new(NewWorktree)),
    );
    if data.worktrees(cx).error().is_some() {
        let label = "The worktrees cannot be read, try again";
        return menu.separator().item(
            item(label, state, WindowState::retry_worktrees)
                .icon(IconName::TriangleAlert),
        );
    }
    let closed = data.closed_worktrees(cx);
    let Some(workspace) = data.workspace.as_ref().filter(|_| !closed.is_empty())
    else {
        return menu;
    };
    let menu = menu
        .separator()
        .item(PopupMenuItem::label("Worktrees that are not open"));
    closed.into_iter().fold(menu, |menu, worktree| {
        let (cwd, main) = (worktree.cwd.clone(), workspace.main.clone());
        menu.item(
            item(worktree.name.clone(), state, move |state, cx| {
                state.open_worktree(cwd.clone(), main.clone(), None, cx);
            })
            .icon(IconName::GitBranch),
        )
    })
}

/// The form of a new worktree of the repository in sight. A branch that exists is checked out, another one is
/// made.
pub(crate) fn new_worktree(
    state: Entity<WindowState>,
    window: &mut Window,
    cx: &mut App,
) {
    state.read(cx).note("open form", "new worktree");
    let field = |label, placeholder| Field {
        label,
        placeholder,
        value: String::new(),
    };
    let fields = vec![
        field("Branch", "invoice-export, a new one or one that exists"),
        field(
            "A new branch begins at",
            "The last commit of the main folder",
        ),
        field("Folder", ".claude/worktrees, by the name of the branch"),
    ];
    open_form(
        "New worktree",
        "Add",
        fields,
        move |mut values, cx| {
            let mut last = || {
                let value = values.pop().unwrap_or_default();
                Some(value.trim().to_string()).filter(|it| !it.is_empty())
            };
            let (folder, from) = (last().map(PathBuf::from), last());
            let branch = last().unwrap_or_default();
            state
                .update(cx, |state, cx| state.add_worktree(branch, from, folder, cx))
        },
        window,
        cx,
    );
}

/// The selected one says nothing of its threads, the row below has them.
fn workspace_tab(
    workspace: &Workspace,
    state: &Entity<WindowState>,
    cx: &App,
) -> impl IntoElement + use<> {
    let data = state.read(cx);
    let selected = data.workspace.as_ref().map(|it| &it.id);
    let is_selected = selected == Some(&workspace.id);
    let attention = if is_selected {
        None
    } else {
        data.attention_of(&workspace.id, cx)
    };
    let is_deleted = data.is_deleted(workspace, cx);
    let trouble = match (is_deleted, workspace.missing) {
        (true, _) => Some("it is being deleted"),
        (false, true) => Some("its folder is missing"),
        (false, false) => None,
    };
    let look = Look {
        id: format!("workspace-tab-{}", workspace.id).into(),
        name: workspace.name.clone().into(),
        icon: workspace.is_worktree().then_some(IconName::GitBranch),
        trouble,
        attention,
        is_selected,
    };
    let tip = trouble.map_or_else(
        || workspace.label.clone(),
        |trouble| format!("{}  ·  {trouble}", workspace.label),
    );
    let (selecting, clicked) = (state.clone(), workspace.clone());
    let (of_menu, in_menu) = (state.clone(), workspace.clone());

    state_tab(look, cx)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(move |_, _, cx| {
            if !is_selected {
                selecting.update(cx, |state, cx| {
                    state.select_workspace(clicked.clone(), cx);
                });
            }
        })
        .context_menu(move |menu, _, cx| tab_menu(menu, &in_menu, &of_menu, cx))
}

fn tab_menu(
    menu: PopupMenu,
    workspace: &Workspace,
    state: &Entity<WindowState>,
    cx: &App,
) -> PopupMenu {
    let (renaming, renamed) = (state.clone(), workspace.clone());
    let menu = menu.item(
        PopupMenuItem::new("Rename…")
            .icon(IconName::Pencil)
            .on_click(move |_, window, cx| {
                rename_workspace(renaming.clone(), renamed.clone(), window, cx);
            }),
    );
    let moves = [
        ("Move left", IconName::ArrowLeft, true),
        ("Move right", IconName::ArrowRight, false),
    ];
    let menu = moves.into_iter().fold(menu, |menu, (label, icon, is_up)| {
        if !state.read(cx).can_move_workspace(&workspace.id, is_up, cx) {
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
    let menu = menu.separator().item(
        item("Remove from the list", state, move |state, cx| {
            state.remove_workspace(id.clone(), cx);
        })
        .icon(IconName::Minus),
    );
    // One whose folder is gone has nothing more to delete.
    let can_delete = workspace.is_worktree()
        && !workspace.missing
        && !state.read(cx).is_deleted(workspace, cx);
    if !can_delete {
        return menu;
    }
    let id = workspace.id.clone();
    menu.item(
        item("Delete worktree…", state, move |state, cx| {
            state.delete_worktree(&id, cx);
        })
        .icon(IconName::Trash),
    )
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

/// The form with the name of the workspace, the palette opens it too.
pub(crate) fn rename_workspace(
    state: Entity<WindowState>,
    workspace: Workspace,
    window: &mut Window,
    cx: &mut App,
) {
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
