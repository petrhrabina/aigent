//! The title bar of the window. The application draws it, the system adds only its three buttons.

use gpui_kit::component::{
    ActiveTheme, Disableable, IconName, Selectable, Sizable, StyledExt, TitleBar,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Anchor, App, Entity, IntoElement, ParentElement, Pixels, Rems, Size, Styled,
    TitlebarOptions, WindowOptions, assets, div, px, rems, size,
};
use window::{WindowPlace, WindowState};

use crate::actions::{
    GoBack, GoForward, OpenKeymapFile, OpenPalette, OpenSettings, OpenThemes,
    ToggleSidebar,
};
use crate::place::bounds_for;

const NAME: &str = "Aigent";

/// The place for the buttons of macOS.
const WINDOW_BUTTONS: Pixels = px(80.);

/// That of the kit, but it grows with the letters.
const HEIGHT: Rems = rems(2.125);

/// The sidebar and the panel of a thread still fit into it.
const SMALLEST: Size<Pixels> = size(px(720.), px(480.));

/// A window whose title bar the application draws, at the place of the last run.
pub fn window_options(place: Option<&WindowPlace>, cx: &App) -> WindowOptions {
    let (display_id, bounds) = bounds_for(place, cx);
    WindowOptions {
        display_id,
        window_bounds: Some(bounds),
        window_min_size: Some(SMALLEST),
        titlebar: Some(TitlebarOptions {
            // The bar does not show the title, it is for the switcher of windows and Mission
            // Control.
            title: Some(NAME.into()),
            ..TitleBar::title_bar_options()
        }),
        // Of the same space as the display. GPUI draws the numbers of a colour as they are, with it and
        // without it, but only so a terminal can say which colour it means.
        use_display_p3: true,
        ..TitleBar::window_options()
    }
}

/// Above the sidebar the bar has its colour and width, so the two look like one, and in it are the
/// switch of the sidebar and the arrows of the history. Then come the `tabs` of workspaces, and on the right
/// the button of the palette, the tasks of the Taskfile and the menu of the application.
pub(crate) fn title_bar(
    state: &Entity<WindowState>,
    tabs: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    let data = state.read(cx);
    let has_panel = data.shown_panel(cx).is_some();
    let theme = cx.theme();
    let arrow = |id: &'static str,
                 icon: IconName,
                 tooltip: &'static str,
                 is_enabled: bool| {
        Button::new(id)
            .ghost()
            .xsmall()
            .icon(icon)
            .tooltip(tooltip)
            .disabled(!is_enabled)
    };
    let sidebar = Button::new("toggle-sidebar")
        .ghost()
        .xsmall()
        .icon(IconName::PanelLeft)
        .selected(has_panel)
        .tooltip("Sidebar")
        .on_click(|_, window, cx| {
            window.dispatch_action(Box::new(ToggleSidebar), cx);
        });
    let back = arrow(
        "go-back",
        IconName::ArrowLeft,
        "Back",
        !data.back.is_empty(),
    )
    .on_click(|_, window, cx| window.dispatch_action(Box::new(GoBack), cx));
    let forward = arrow(
        "go-forward",
        IconName::ArrowRight,
        "Forward",
        !data.forward.is_empty(),
    )
    .on_click(|_, window, cx| window.dispatch_action(Box::new(GoForward), cx));
    let palette = Button::new("open-palette")
        .ghost()
        .xsmall()
        .icon(IconName::Search)
        .tooltip_with_action("Go to a file or run a command", &OpenPalette, None)
        .on_click(|_, window, cx| {
            window.dispatch_action(Box::new(OpenPalette), cx);
        });

    TitleBar::new()
        .pl_0()
        .h(HEIGHT)
        .bg(theme.title_bar)
        .child(
            h_flex()
                .h_full()
                .flex_shrink_0()
                .justify_between()
                .pl(WINDOW_BUTTONS)
                .pr_2()
                .when(has_panel, |this| this.w(sidebar::width(true)))
                .when(!has_panel, gpui_kit::Styled::gap_3)
                .bg(theme.sidebar)
                .border_r_1()
                .border_color(theme.sidebar_border)
                .child(div().text_sm().font_semibold().child(NAME))
                .child(h_flex().gap_0p5().child(sidebar).child(back).child(forward)),
        )
        .child(tabs)
        .child(
            h_flex()
                .h_full()
                .flex_shrink_0()
                .gap_1()
                .pr_2()
                .child(palette)
                .when(data.offers_tasks(), |this| this.child(run_menu(state, cx)))
                .when(data.offers_settings(cx), |this| this.child(app_menu())),
        )
}

/// The tasks of the Taskfile of the folder that is worked over. The selected one runs in a new
/// terminal.
fn run_menu(state: &Entity<WindowState>, cx: &App) -> impl IntoElement + use<> {
    let tasks = state.read(cx).tasks(cx).to_vec();
    let entity = state.clone();
    Button::new("run-task")
        .ghost()
        .xsmall()
        .icon(assets::IconName::Play)
        .tooltip("Run a task of the Taskfile")
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            if tasks.is_empty() {
                return menu.item(
                    PopupMenuItem::new("No tasks in this folder").disabled(true),
                );
            }
            tasks.iter().fold(menu.scrollable(true), |menu, task| {
                let (state, name) = (entity.clone(), task.name.clone());
                let label = format!("{}  ·  {}", task.name, task.description);
                menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                    state.update(cx, |state, cx| state.run_task(name.clone(), cx));
                }))
            })
        })
}

/// How the application is set up, the same is in its menu and in the palette.
fn app_menu() -> impl IntoElement {
    Button::new("app-menu")
        .ghost()
        .xsmall()
        .icon(IconName::ChevronDown)
        .tooltip("Menu")
        .dropdown_menu_with_anchor(Anchor::TopRight, |menu, _, _| {
            menu.menu("Settings", Box::new(OpenSettings))
                .menu("Themes", Box::new(OpenThemes))
                .menu("Keymap File", Box::new(OpenKeymapFile))
        })
}
