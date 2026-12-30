//! The window: its title, tabs, and the terminals that share the place of each tab.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable, Theme, ThemeMode};
use gpui_kit::{
    App, AppContext, Bounds, Context, CursorHideMode, Entity, EntityId, Focusable,
    Hsla, InteractiveElement, IntoElement, MouseButton, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, PromptLevel, Render, SharedString, Size,
    StatefulInteractiveElement, Styled, Subscription, TaskExt, TestSupportExt,
    TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, div, open_window, point, px, relative, size,
};

use crate::config::{self, Config};
use crate::gamut::hsla;
use crate::keybinds::{Action, Direction};
use crate::splits::{Axis, Branch, Divider, Splits};
use crate::surface::{Surface, SurfaceEvent};

const TITLE_HEIGHT: Pixels = px(28.);

/// How far from the line between two terminals it can be still pulled.
const GRIP: Pixels = px(5.);

/// Of a window whose size is not in the configuration.
const DEFAULT_SIZE: Size<Pixels> = Size {
    width: px(960.),
    height: px(640.),
};

pub(crate) fn open(config: Arc<Config>, folder: PathBuf, cx: &mut App) {
    wear(&config, cx);
    // What a key does hides the mouse no more than a letter does.
    cx.set_cursor_hide_mode(if config.is_mouse_hidden_by_typing {
        CursorHideMode::OnTyping
    } else {
        CursorHideMode::Never
    });
    let options = options(&config, cx);
    open_window(options, cx, move |window, cx| {
        cx.new(|cx| Terminals::new(&config, folder, window, cx))
    })
    .detach_and_log_err(cx);
}

/// The field of the search has the colours of the kit, which are to be seen on that background.
fn wear(config: &Config, cx: &mut App) {
    let is_light = config.background.perceived_luminance() > 0.5;
    let mode = if is_light {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Theme::change(mode, None, cx);
}

fn options(config: &Config, cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, DEFAULT_SIZE, cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Ghostty".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(8.), px(7.))),
        }),
        use_display_p3: true,
        window_background: appearance(config),
        window_min_size: Some(size(px(160.), px(90.))),
        ..WindowOptions::default()
    }
}

fn appearance(config: &Config) -> WindowBackgroundAppearance {
    if config.background_opacity >= 1. {
        WindowBackgroundAppearance::Opaque
    } else if config.background_blur {
        WindowBackgroundAppearance::Blurred
    } else {
        WindowBackgroundAppearance::Transparent
    }
}

struct Tab {
    splits: Splits<EntityId>,
    surfaces: Vec<(Entity<Surface>, Subscription)>,
    /// The one that the user is in or was the last time.
    active: EntityId,
    /// Only the active one is seen.
    is_zoomed: bool,
}

impl Tab {
    fn surface(&self, id: EntityId) -> Option<&Entity<Surface>> {
        let mut surfaces = self.surfaces.iter().map(|(surface, _)| surface);
        surfaces.find(|it| it.entity_id() == id)
    }

    fn active(&self) -> Option<&Entity<Surface>> {
        self.surface(self.active)
    }
}

/// What closes when the user agrees.
#[derive(Clone, Copy)]
enum Closing {
    Surface(EntityId),
    /// The tab with that terminal.
    Tab(EntityId),
    Window,
    Application,
}

pub(crate) struct Terminals {
    config: Arc<Config>,
    tabs: Vec<Tab>,
    selected: usize,
    /// The line that the user pulls.
    pulled: Option<Divider>,
    /// The size of the configuration was set, which needs to know how big a cell is.
    is_sized: bool,
    _activation: Subscription,
}

impl Terminals {
    pub fn new(
        config: &Arc<Config>,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if let Some(surface) = this.active_surface().cloned() {
                surface.update(cx, |it, cx| it.activation_changed(window, cx));
            }
        });
        let this = cx.entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |it, cx| it.may_close(Closing::Window, window, cx))
        });
        let mut terminals = Self {
            config: config.clone(),
            tabs: Vec::new(),
            selected: 0,
            pulled: None,
            is_sized: false,
            _activation: activation,
        };
        let folder = config.working_directory.clone().unwrap_or(folder);
        terminals.add_tab(folder, config.font_size, window, cx);
        terminals
    }

    fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.selected)
    }

    fn active_surface(&self) -> Option<&Entity<Surface>> {
        self.tab()?.active()
    }

    fn add_surface(
        &self,
        folder: PathBuf,
        font_size: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<Surface>, Subscription) {
        let config = self.config.clone();
        let surface =
            cx.new(|cx| Surface::new(config, folder, font_size, window, cx));
        let watch = cx.subscribe_in(
            &surface,
            window,
            |this, surface, event: &SurfaceEvent, window, cx| {
                this.hear(surface.entity_id(), event, window, cx);
            },
        );
        (surface, watch)
    }

    fn add_tab(
        &mut self,
        folder: PathBuf,
        font_size: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (surface, watch) = self.add_surface(folder, font_size, window, cx);
        let id = surface.entity_id();
        let at = (self.selected + 1).min(self.tabs.len());
        self.tabs.insert(
            at,
            Tab {
                splits: Splits::new(id),
                surfaces: vec![(surface, watch)],
                active: id,
                is_zoomed: false,
            },
        );
        self.select(at, window, cx);
    }

    fn select(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = at.min(self.tabs.len().saturating_sub(1));
        self.come_to_active(window, cx);
    }

    fn come_to_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(surface) = self.active_surface() {
            surface.focus_handle(cx).focus(window, cx);
        }
        self.write_title(window, cx);
        cx.notify();
    }

    fn write_title(&self, window: &mut Window, cx: &App) {
        if let Some(surface) = self.active_surface() {
            window.set_window_title(&surface.read(cx).title());
        }
    }

    /// Which tab has the terminal.
    fn tab_of(&self, id: EntityId) -> Option<usize> {
        self.tabs.iter().position(|it| it.surface(id).is_some())
    }

    fn hear(
        &mut self,
        id: EntityId,
        event: &SurfaceEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SurfaceEvent::Action(action) => self.act(id, action, window, cx),
            SurfaceEvent::Titled => {
                self.write_title(window, cx);
                cx.notify();
            }
            SurfaceEvent::Focused => {
                if let Some(at) = self.tab_of(id) {
                    self.tabs[at].active = id;
                    self.write_title(window, cx);
                    cx.notify();
                }
            }
            SurfaceEvent::Closed => self.close_surface(id, window, cx),
        }
    }

    fn act(
        &mut self,
        id: EntityId,
        action: &Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.tabs.len();
        let Some(surface) = self.active_surface().cloned() else {
            return;
        };
        match action {
            Action::FontSize(by) => {
                surface.update(cx, |it, cx| it.change_font(*by, cx));
            }
            Action::NewSplit(direction) => self.split(id, *direction, window, cx),
            Action::NewTab => {
                let (folder, font) =
                    (surface.read(cx).folder(), surface.read(cx).font_size());
                self.add_tab(folder, font, window, cx);
            }
            Action::NewWindow => {
                let folder = surface.read(cx).folder();
                open(self.config.clone(), folder, cx);
            }
            Action::PreviousTab => {
                self.select((self.selected + count - 1) % count, window, cx);
            }
            Action::NextTab => self.select((self.selected + 1) % count, window, cx),
            Action::GoToTab(at) => self.select(at.saturating_sub(1), window, cx),
            Action::LastTab => self.select(count - 1, window, cx),
            Action::CloseSurface => self.close(Closing::Surface(id), window, cx),
            Action::CloseTab => self.close(Closing::Tab(id), window, cx),
            Action::CloseWindow => self.close(Closing::Window, window, cx),
            Action::Quit => self.close(Closing::Application, window, cx),
            Action::ToggleFullscreen => window.toggle_fullscreen(),
            Action::ReloadConfig => self.reload(window, cx),
            Action::OpenConfig => {
                if let Some(path) = config::path() {
                    cx.open_with_system(&path);
                }
            }
            Action::GoToSplit(_)
            | Action::ResizeSplit(..)
            | Action::EqualizeSplits
            | Action::ToggleSplitZoom => self.arrange(id, action, window, cx),
            // The terminal does these by itself.
            Action::Surface(_) | Action::Ignore => {}
        }
    }

    /// What changes the places of the terminals of the tab.
    fn arrange(
        &mut self,
        id: EntityId,
        action: &Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let whole = self.place_of_splits(window);
        let Some(tab) = self.tabs.get_mut(self.selected) else {
            return;
        };
        match action {
            Action::GoToSplit(go) => {
                if let Some(next) = tab.splits.neighbour(id, *go) {
                    tab.active = next;
                    tab.is_zoomed = false;
                }
            }
            Action::ResizeSplit(direction, by) => {
                let length = match direction {
                    Direction::Left | Direction::Right => whole.width,
                    Direction::Up | Direction::Down => whole.height,
                };
                tab.splits.resize(id, *direction, px(*by) / length);
            }
            Action::EqualizeSplits => tab.splits.equalize(),
            Action::ToggleSplitZoom => {
                tab.is_zoomed = !tab.is_zoomed && tab.surfaces.len() > 1;
            }
            _ => {}
        }
        self.come_to_active(window, cx);
    }

    fn split(
        &mut self,
        id: EntityId,
        direction: Option<Direction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(surface) = self.active_surface().cloned() else {
            return;
        };
        let whole = self.place_of_splits(window);
        let (folder, font) = {
            let surface = surface.read(cx);
            (surface.folder(), surface.font_size())
        };
        let added = self.add_surface(folder, font, window, cx);
        let Some(tab) = self.tabs.get_mut(self.selected) else {
            return;
        };
        let direction = direction.unwrap_or_else(|| {
            let (places, _) = tab.splits.places();
            let place = places.into_iter().find(|(it, _)| *it == id);
            let is_wide = place.is_none_or(|(_, it)| {
                whole.width * it.width > whole.height * it.height
            });
            if is_wide {
                Direction::Right
            } else {
                Direction::Down
            }
        });
        let new = added.0.entity_id();
        tab.splits.split(id, direction, new);
        tab.surfaces.push(added);
        tab.active = new;
        tab.is_zoomed = false;
        self.come_to_active(window, cx);
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.config = Arc::new(Config::load());
        wear(&self.config, cx);
        window.set_background_appearance(appearance(&self.config));
        for (surface, _) in self.tabs.iter().flat_map(|it| &it.surfaces) {
            let config = self.config.clone();
            surface.update(cx, |it, cx| it.configure(config, cx));
        }
        cx.notify();
    }

    // Closing

    fn close(
        &mut self,
        closing: Closing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.may_close(closing, window, cx) {
            self.close_now(closing, window, cx);
        }
    }

    /// Asks the user first when a program would end by it. After a yes it closes by itself.
    fn may_close(
        &mut self,
        closing: Closing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tab = match closing {
            Closing::Surface(id) | Closing::Tab(id) => {
                self.tab_of(id).map(|at| &self.tabs[at])
            }
            Closing::Window | Closing::Application => None,
        };
        let all = tab.map_or(&self.tabs[..], std::slice::from_ref);
        let surfaces = all.iter().flat_map(|it| &it.surfaces);
        let mut ending = surfaces.map(|(it, _)| it).filter(|it| match closing {
            Closing::Surface(id) => it.entity_id() == id,
            _ => true,
        });
        let running = ending.find_map(|it| it.read(cx).running());
        let Some(running) = running.filter(|_| self.config.does_confirm_close)
        else {
            return true;
        };
        let what = match closing {
            Closing::Surface(_) => "Close this terminal?",
            Closing::Tab(_) => "Close this tab?",
            Closing::Window => "Close this window?",
            Closing::Application => "Quit?",
        };
        let detail = format!("“{running}” still runs in it and will end.");
        let answer = window.prompt(
            PromptLevel::Warning,
            what,
            Some(&detail),
            &["Close", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let closed = this.update_in(cx, |this, window, cx| {
                    this.close_now(closing, window, cx);
                });
                if closed.is_err() {
                    tracing::debug!("the window was closed in the meantime");
                }
            }
        })
        .detach();
        false
    }

    fn close_now(
        &mut self,
        closing: Closing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match closing {
            Closing::Surface(id) => self.close_surface(id, window, cx),
            Closing::Tab(id) => {
                if let Some(at) = self.tab_of(id) {
                    self.remove_tab(at, window, cx);
                }
            }
            Closing::Window => window.remove_window(),
            Closing::Application => cx.quit(),
        }
    }

    fn close_surface(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.tab_of(id) else {
            return;
        };
        let tab = &mut self.tabs[at];
        let next = tab.splits.neighbour(id, crate::keybinds::Go::Previous);
        if !tab.splits.remove(id) {
            return self.remove_tab(at, window, cx);
        }
        tab.surfaces.retain(|(it, _)| it.entity_id() != id);
        tab.is_zoomed = false;
        if tab.active == id
            && let Some(next) = next
        {
            tab.active = next;
        }
        if at == self.selected {
            self.come_to_active(window, cx);
        }
    }

    fn remove_tab(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs.remove(at);
        if self.tabs.is_empty() {
            window.remove_window();
            return;
        }
        let selected = if at < self.selected {
            self.selected - 1
        } else {
            self.selected
        };
        self.select(selected, window, cx);
    }

    // How it looks

    fn place_of_splits(&self, window: &Window) -> Size<Pixels> {
        let whole = window.viewport_size();
        let bars = if self.tabs.len() > 1 { 2. } else { 1. };
        size(whole.width, whole.height - TITLE_HEIGHT * bars)
    }

    /// The first window of the size from the configuration, once the size of a cell is known.
    fn fit(&mut self, window: &mut Window, cx: &App) {
        let Some((columns, rows)) = self.config.window_size else {
            return;
        };
        let cell = self.active_surface().and_then(|it| it.read(cx).cell());
        let Some(cell) = cell.filter(|_| !self.is_sized) else {
            return;
        };
        self.is_sized = true;
        let (x, y) = (self.config.padding_x, self.config.padding_y);
        window.resize(size(
            cell.width * f32::from(columns) + px(x.0 + x.1),
            cell.height * f32::from(rows) + px(y.0 + y.1) + TITLE_HEIGHT,
        ));
    }

    fn pull(
        &mut self,
        event: &MouseMoveEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let whole = self.place_of_splits(window);
        let top = window.viewport_size().height - whole.height;
        let Some(divider) = self.pulled.clone() else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.pulled = None;
            return;
        }
        let place = divider.place;
        let ratio = match divider.axis {
            Axis::Horizontal => {
                (event.position.x / whole.width - place.x) / place.width
            }
            Axis::Vertical => {
                ((event.position.y - top) / whole.height - place.y) / place.height
            }
        };
        if let Some(tab) = self.tabs.get_mut(self.selected) {
            tab.splits.set_ratio(&divider.branch, ratio);
            cx.notify();
        }
    }

    fn title_bar(&self, foreground: Hsla, cx: &App) -> impl IntoElement + use<> {
        let surface = self.active_surface();
        let title = surface.map_or_default(|it| it.read(cx).title());
        let is_zoomed = self.tab().is_some_and(|it| it.is_zoomed);
        div()
            .id("title")
            .test_support()
            .h(TITLE_HEIGHT)
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .px(px(80.))
            .text_size(px(13.))
            .text_color(foreground.opacity(0.85))
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count == 2 {
                    window.titlebar_double_click();
                }
            })
            .child(div().truncate().child(title))
            .children(is_zoomed.then(|| div().pl_2().child("🔍")))
    }

    fn tab_bar(
        &self,
        foreground: Hsla,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let tabs = self.tabs.iter().enumerate().map(|(at, tab)| {
            let is_selected = at == self.selected;
            let id = tab.active;
            let title = tab.active().map(|it| it.read(cx).title());
            let key = if at < 8 {
                format!("⌘{}", at + 1)
            } else {
                String::new()
            };
            let closed = SharedString::from(format!("close-tab-{at}"));
            div()
                .id(("tab", at))
                .test_support()
                .group("tab")
                .flex_1()
                .min_w_0()
                .h_full()
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .border_1()
                .border_color(foreground.opacity(0.08))
                .when_selected(is_selected, foreground)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.select(at, window, cx);
                    }),
                )
                .child(
                    div()
                        .id(closed)
                        .invisible()
                        .group_hover("tab", Styled::visible)
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(
                                "Close the tab",
                            )
                            .build(window, cx)
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close(Closing::Tab(id), window, cx);
                            }),
                        )
                        .child(Icon::new(IconName::X).xsmall()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_center()
                        .child(title.unwrap_or_default()),
                )
                .child(div().text_color(foreground.opacity(0.4)).child(key))
        });
        div()
            .h(TITLE_HEIGHT)
            .w_full()
            .flex_none()
            .flex()
            .text_size(px(12.))
            .text_color(foreground.opacity(0.85))
            .children(tabs)
    }

    fn splits(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let whole = div().relative().flex_1().min_h_0().w_full();
        let Some(tab) = self.tab() else {
            return whole;
        };
        if tab.is_zoomed {
            return whole.children(tab.active().cloned());
        }
        let (places, dividers) = tab.splits.places();
        let is_alone = places.len() == 1;
        let shade = self
            .config
            .unfocused_split_fill
            .unwrap_or(self.config.background);
        let shade = hsla(shade).opacity(1. - self.config.unfocused_split_opacity);
        let surfaces = places.into_iter().filter_map(|(id, place)| {
            let surface = tab.surface(id)?.clone();
            let is_shaded =
                !is_alone && !surface.focus_handle(cx).contains_focused(window, cx);
            Some(
                div()
                    .absolute()
                    .left(relative(place.x))
                    .top(relative(place.y))
                    .w(relative(place.width))
                    .h(relative(place.height))
                    .overflow_hidden()
                    .child(surface)
                    .children(
                        is_shaded.then(|| div().absolute().size_full().bg(shade)),
                    ),
            )
        });
        let surfaces: Vec<_> = surfaces.collect();
        let foreground = hsla(self.config.foreground);
        let color = match self.config.split_divider {
            Some(color) => hsla(color),
            None => foreground.opacity(0.2),
        };
        let lines = dividers.into_iter().map(|it| Self::line(it, color, cx));
        let lines: Vec<_> = lines.collect();
        whole.children(surfaces).children(lines)
    }

    /// The line between two terminals, in the middle of the place where it can be pulled.
    fn line(
        divider: Divider,
        color: Hsla,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let place = divider.place;
        let name = |branch: &Branch| {
            let way = branch.iter().map(|it| if *it { '1' } else { '0' });
            SharedString::from(format!("divider-{}", way.collect::<String>()))
        };
        let grip = div().id(name(&divider.branch)).absolute().flex();
        let grip = match divider.axis {
            Axis::Horizontal => grip
                .left(relative(place.x + place.width * divider.ratio))
                .top(relative(place.y))
                .h(relative(place.height))
                .w(GRIP * 2.)
                .ml(-GRIP)
                .justify_center()
                .cursor_col_resize()
                .child(div().w(px(1.)).h_full().bg(color)),
            Axis::Vertical => grip
                .left(relative(place.x))
                .top(relative(place.y + place.height * divider.ratio))
                .w(relative(place.width))
                .h(GRIP * 2.)
                .mt(-GRIP)
                .items_center()
                .cursor_row_resize()
                .child(div().h(px(1.)).w_full().bg(color)),
        };
        grip.occlude().on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.pulled = Some(divider.clone());
                cx.stop_propagation();
            }),
        )
    }
}

#[cfg(test)]
impl Terminals {
    /// Of the terminals that are seen, in the order of their places.
    pub fn frames(&self, cx: &App) -> Vec<crate::frame::Frame> {
        let Some(tab) = self.tab() else {
            return Vec::new();
        };
        let (places, _) = tab.splits.places();
        let seen = places.into_iter().map(|(id, _)| id);
        let seen = seen.filter(|id| !tab.is_zoomed || *id == tab.active);
        seen.filter_map(|id| tab.surface(id)?.read(cx).frame())
            .collect()
    }

    pub fn titles(&self, cx: &App) -> Vec<String> {
        let tabs = self.tabs.iter().filter_map(Tab::active);
        tabs.map(|it| it.read(cx).title().to_string()).collect()
    }
}

/// How the tab that is seen differs from the others.
trait Selected: Styled + Sized {
    fn when_selected(self, is_selected: bool, foreground: Hsla) -> Self {
        if is_selected {
            self.bg(foreground.opacity(0.1))
        } else {
            self.text_color(foreground.opacity(0.5))
        }
    }
}

impl<T: Styled> Selected for T {}

impl Render for Terminals {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.fit(window, cx);
        let foreground = hsla(self.config.foreground);
        let background = hsla(self.config.background);
        let has_tabs = self.tabs.len() > 1;
        let title = self.title_bar(foreground, cx);
        let tabs = has_tabs.then(|| self.tab_bar(foreground, cx));
        let splits = self.splits(window, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(background.opacity(self.config.background_opacity))
            .on_mouse_move(cx.listener(|this, event, window, cx| {
                this.pull(event, window, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.pulled = None),
            )
            .child(title)
            .children(tabs)
            .child(splits)
    }
}
