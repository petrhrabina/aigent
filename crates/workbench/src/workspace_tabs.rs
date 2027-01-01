//! The tabs of workspaces in the title bar, each with the state of its threads, and what can be done with one.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{ContextMenuExt, PopupMenu, PopupMenuItem},
    tooltip::Tooltip,
};
use gpui_kit::{
    App, Context, Entity, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, rems,
};
use loadable::Loadable;
use ui::{Field, open_form};
use window::WindowState;
use workspace::Workspace;

use crate::Workbench;
use crate::actions::AddWorkspace;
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
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(AddWorkspace), cx);
                    }),
            )
            // Something to move the window by stays also when the tabs do not fit.
            .child(div().flex_1().min_w(rems(1.5)).h_full())
    }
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
    let look = Look {
        id: format!("workspace-tab-{}", workspace.id).into(),
        name: workspace.name.clone().into(),
        trouble: workspace.missing.then_some("its folder is missing"),
        attention,
        is_selected,
    };
    let tip = if workspace.missing {
        format!("{}  ·  the folder is missing", workspace.label)
    } else {
        workspace.label.clone()
    };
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
    menu.separator().item(
        item("Remove from the list", state, move |state, cx| {
            state.remove_workspace(id.clone(), cx);
        })
        .icon(IconName::Minus),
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
