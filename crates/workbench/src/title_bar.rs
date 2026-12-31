//! The title bar of the window. The application draws it, the system adds only its three buttons.

use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, Selectable, Sizable, StyledExt,
    TitleBar,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Anchor, App, Entity, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Rems, Size, StatefulInteractiveElement, Styled,
    TestSupportExt, TitlebarOptions, Window, WindowOptions, assets, div, px, rems,
    size,
};
use window::{WindowPlace, WindowState};

use crate::actions::{
    GoBack, GoForward, OpenKeymapFile, OpenPalette, OpenSettings, OpenThemes,
    ToggleSidebar,
};
use crate::keymap;
use crate::place::bounds_for;

const NAME: &str = "Aigent";

/// The place for the buttons of macOS.
const WINDOW_BUTTONS: Pixels = px(80.);

const PALETTE_WIDTH: Pixels = px(520.);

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
/// switch of the sidebar and the arrows of the history. In the middle is the field that opens the
/// palette, on the right the tasks of the Taskfile and the menu of the application.
pub(crate) fn title_bar(
    state: &Entity<WindowState>,
    window: &Window,
    cx: &App,
) -> impl IntoElement + use<> {
    let data = state.read(cx);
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
        .selected(!data.is_sidebar_collapsed)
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
                .when(!data.is_sidebar_collapsed, |this| this.w(sidebar::WIDTH))
                .when(data.is_sidebar_collapsed, gpui_kit::Styled::gap_3)
                .bg(theme.sidebar)
                .border_r_1()
                .border_color(theme.sidebar_border)
                .child(div().text_sm().font_semibold().child(NAME))
                .child(h_flex().gap_0p5().child(sidebar).child(back).child(forward)),
        )
        .child(
            h_flex()
                .h_full()
                .flex_1()
                .min_w_0()
                .justify_center()
                .px_3()
                .child(palette_field(state, window, cx)),
        )
        .child(
            h_flex()
                .h_full()
                .flex_shrink_0()
                .gap_1()
                .pr_2()
                .when(data.offers_tasks(), |this| this.child(run_menu(state, cx)))
                .when(data.offers_settings(cx), |this| this.child(app_menu())),
        )
}

/// The field in the middle of the bar: where the user is, and the key of the palette. A click opens
/// it as its key does.
fn palette_field(
    state: &Entity<WindowState>,
    window: &Window,
    cx: &App,
) -> impl IntoElement + use<> {
    let data = state.read(cx);
    let theme = cx.theme();
    let workspace = data.workspace.as_ref().map(|it| it.name.clone());
    let project = data.current_project(cx).map(|it| it.name.clone());
    let place = match (workspace, project) {
        (Some(workspace), Some(project)) => format!("{workspace}  ›  {project}"),
        (Some(workspace), None) => workspace,
        (None, _) => "No workspace".to_string(),
    };

    h_flex()
        .id("palette-field")
        .test_support()
        .w(PALETTE_WIDTH)
        .max_w_full()
        .h_6()
        .gap_2()
        .px_2()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .text_xs()
        .text_color(theme.muted_foreground)
        .cursor_pointer()
        .hover(|this| this.border_color(theme.ring))
        .child(Icon::new(IconName::Search).xsmall())
        .child(div().flex_1().min_w_0().truncate().child(place))
        .children(
            keymap::key_of(&OpenPalette, None, window)
                .map(|it| it.appearance(false)),
        )
        // A press in the bar would begin to move the window.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(|_, window, cx| window.dispatch_action(Box::new(OpenPalette), cx))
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
