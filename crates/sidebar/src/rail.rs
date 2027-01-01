//! The rail with an icon for each panel. It is at the edge of the window also when the panel is hidden.

use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Placement, Selectable, Sizable,
    badge::Badge,
    button::{Button, ButtonVariants},
    v_flex,
};
use gpui_kit::{
    App, Entity, InteractiveElement, IntoElement, ParentElement, Rems, Styled,
    TestSupportExt, assets, rems,
};
use window::{Panel, WindowState};

/// 48 pixels with letters of the usual size.
pub(crate) const WIDTH: Rems = rems(3.);

/// In the order of the icons.
const PANELS: [Panel; 6] = [
    Panel::FileExplorer,
    Panel::Search,
    Panel::Changes,
    Panel::Places,
    Panel::Pages,
    Panel::Workflows,
];

/// The heading of the panel, and the tooltip and the id of its icon.
pub(crate) fn title(panel: Panel) -> &'static str {
    match panel {
        Panel::FileExplorer => "Explorer",
        Panel::Search => "Search",
        Panel::Changes => "Changes",
        Panel::Places => "References",
        Panel::Pages => "Pages",
        Panel::Workflows => "Workflows",
    }
}

fn icon(panel: Panel) -> Icon {
    match panel {
        Panel::FileExplorer => IconName::Folder.into(),
        Panel::Search => IconName::Search.into(),
        Panel::Changes => assets::IconName::GitCompare.into(),
        Panel::Places => assets::IconName::TextSearch.into(),
        Panel::Pages => IconName::BookOpen.into(),
        Panel::Workflows => assets::IconName::Workflow.into(),
    }
}

/// A click on an icon shows its panel, and hides it when it is shown already.
pub(crate) fn rail(
    state: &Entity<WindowState>,
    cx: &App,
) -> impl IntoElement + use<> {
    let data = state.read(cx);
    let shown = data.shown_panel(cx);
    let changes = data.git_status(cx).map_or(0, |git| git.changes.len());
    let offered = PANELS.into_iter().filter(|it| data.offers_panel(*it, cx));
    let icons = offered.map(|panel| {
        let count = if panel == Panel::Changes { changes } else { 0 };
        let state = state.clone();
        let button = Button::new(title(panel))
            .ghost()
            .large()
            .icon(icon(panel))
            .selected(shown == Some(panel))
            .tooltip(title(panel))
            .tooltip_placement(Placement::Right)
            .on_click(move |_, _, cx| {
                state.update(cx, |state, cx| state.toggle_panel(panel, cx));
            });
        Badge::new()
            .count(count)
            .color(cx.theme().info)
            .child(button)
    });
    v_flex()
        .id("rail")
        .test_support()
        .w(WIDTH)
        .h_full()
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .py_2()
        .border_r_1()
        .border_color(cx.theme().sidebar_border)
        .children(icons)
}
