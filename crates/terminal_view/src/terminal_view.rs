//! The terminals in the bottom panel: [`TerminalPanels`] has their tabs and splits, [`TerminalView`] is
//! one of them, and in it a surface draws the screen and takes the keys and the mouse.

mod actions;
mod drawing;
mod gamut;
mod keys;
mod look;
mod panels;
mod skin;
mod sprites;
mod surface;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::dock::{
    BasePanel, Panel, PanelControl, PanelEvent, PanelInfo, PanelState,
};
use gpui_kit::component::{ActiveTheme, Icon, Sizable, h_flex, v_flex};
use gpui_kit::{
    Action, App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Pixels, Render, Role,
    SharedString, StatefulInteractiveElement, Styled, Subscription, TestSupportExt,
    Window, div, px,
};
use serde_json::json;
use terminal::{Id, Phase, Terminal, Terminals};
use window::WindowState;

use crate::surface::Surface;

pub use actions::{
    ClearTerminal, CloseTerminal, DeleteToLineEnd, DeleteToLineStart,
    DeleteWordLeft, DeleteWordRight, FindNext, FindPrevious, LineEnd, LineStart,
    NewTerminal, NextPrompt, NextTerminal, PreviousPrompt, PreviousTerminal,
    ResizeTerminalDown, ResizeTerminalLeft, ResizeTerminalRight, ResizeTerminalUp,
    SearchSelection, SearchTerminal, SelectAll, SplitTerminalDown,
    SplitTerminalLeft, SplitTerminalRight, SplitTerminalUp, WordLeft, WordRight,
    ZoomTerminal,
};
pub use panels::TerminalPanels;
pub use surface::Act;

/// The name of the panel in a saved layout.
const PANEL: &str = "terminal";

/// A longer title is cut.
const TITLE_WIDTH: Pixels = px(200.);

pub struct TerminalView {
    state: Entity<WindowState>,
    id: Id,
    terminal: Entity<Terminal>,
    surface: Entity<Surface>,
    _watches: [Subscription; 2],
}

impl TerminalView {
    fn new(
        state: Entity<WindowState>,
        terminals: Entity<Terminals>,
        id: Id,
        terminal: Entity<Terminal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let surface = {
            let (state, terminal) = (state.clone(), terminal.clone());
            cx.new(|cx| Surface::new(state, terminals, id, terminal, window, cx))
        };
        let watches = [
            // Its name or its end.
            cx.observe(&terminal, |_, _, cx| cx.notify()),
            cx.subscribe(&surface, |_, _, _, cx| cx.notify()),
        ];
        Self {
            state,
            id,
            terminal,
            surface,
            _watches: watches,
        }
    }

    fn id(&self) -> Id {
        self.id
    }

    fn come_to(&self, window: &mut Window, cx: &mut App) {
        self.surface.update(cx, |it, cx| it.come_to(window, cx));
    }

    fn act(&self, act: Act, window: &mut Window, cx: &mut App) {
        self.surface.update(cx, |it, cx| it.act(act, window, cx));
    }

    // How it looks

    fn name(&self, cx: &App) -> SharedString {
        let name = self.plain_name(cx);
        if self.surface.read(cx).has_bell() {
            format!("🔔 {name}").into()
        } else {
            name
        }
    }

    fn plain_name(&self, cx: &App) -> SharedString {
        let terminal = self.terminal.read(cx);
        if let Some(task) = terminal.task() {
            return format!("task {task}").into();
        }
        if let Some(title) = terminal.title() {
            return title.to_string().into();
        }
        let folder = terminal.folder();
        let name = folder.file_name().unwrap_or(folder.as_os_str());
        name.to_string_lossy().into_owned().into()
    }

    /// What is said below a terminal that has ended.
    fn end(&self, cx: &App) -> Option<impl IntoElement> {
        let theme = cx.theme();
        let (text, color) = match self.terminal.read(cx).phase() {
            Phase::Starting | Phase::Running => return None,
            Phase::Ended(Some(0)) => {
                ("Done, exit code 0".to_string(), theme.success)
            }
            Phase::Ended(Some(code)) => {
                (format!("Failed, exit code {code}"), theme.danger)
            }
            Phase::Ended(None) => ("Ended by a signal".to_string(), theme.danger),
            Phase::Failed(reason) => {
                (format!("Does not run: {reason}"), theme.danger)
            }
        };
        Some(
            div()
                .id("terminal-end")
                .test_support()
                .role(Role::Label)
                .aria_label(text.clone())
                .w_full()
                .px_3()
                .py_1()
                .border_t_1()
                .border_color(theme.border)
                .text_sm()
                .text_color(color)
                .child(text),
        )
    }
}

impl Render for TerminalView {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let surface = self.surface.clone();
        v_flex()
            .size_full()
            .child(div().w_full().flex_1().min_h_0().child(surface))
            .children(self.end(cx))
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.surface.focus_handle(cx)
    }
}

impl EventEmitter<PanelEvent> for TerminalView {}

impl BasePanel for TerminalView {
    fn panel_name(&self) -> &'static str {
        PANEL
    }

    /// The dock would close it without a question, so the button in the title does it.
    fn closable(&self, _: &App) -> bool {
        false
    }

    fn set_active(
        &mut self,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.surface
            .update(cx, |it, cx| it.set_shown(active, window, cx));
        cx.notify();
    }

    fn dump(&self, _: &App) -> PanelState {
        PanelState {
            info: PanelInfo::panel(json!(self.id.to_string())),
            ..PanelState::new(PANEL)
        }
    }
}

impl Panel for TerminalView {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let icon = match self.terminal.read(cx).phase() {
            Phase::Starting | Phase::Running => Icon::new(IconName::SquareTerminal),
            Phase::Ended(Some(0)) => {
                Icon::new(IconName::CircleCheck).text_color(theme.success)
            }
            Phase::Ended(_) | Phase::Failed(_) => {
                Icon::new(IconName::CircleX).text_color(theme.danger)
            }
        };
        let (state, id) = (self.state.clone(), self.id);
        let name = self.name(cx);
        h_flex()
            .gap_1p5()
            .child(icon.xsmall())
            .child(
                div()
                    .id("terminal-name")
                    .test_support()
                    .role(Role::Label)
                    .aria_label(name.clone())
                    .max_w(TITLE_WIDTH)
                    .truncate()
                    .child(name),
            )
            .child(
                Button::new(SharedString::from(format!("close-terminal-{id}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::X)
                    .tooltip("Close the terminal")
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        state.update(cx, |state, cx| {
                            state.close_terminal(id, cx);
                        });
                    }),
            )
    }

    /// Its command zooms it. While it is zoomed, the kit has a button for the way back.
    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        None
    }

    fn toolbar_buttons(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Vec<Button>> {
        // The action is about the terminal the user is in, so first they come to this one.
        let button = |id: &'static str,
                      icon: IconName,
                      does: &'static str,
                      action: Box<dyn Action>| {
            Button::new(id)
                .icon(icon)
                .tooltip(does)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.come_to(window, cx);
                    window.dispatch_action(action.boxed_clone(), cx);
                }))
        };
        let hiding = self.state.clone();
        let hide = Button::new("hide-bottom")
            .icon(IconName::ChevronDown)
            .tooltip("Hide the panel")
            .on_click(move |_, _, cx| {
                hiding.update(cx, window::WindowState::toggle_bottom);
            });
        Some(vec![
            button(
                "new-terminal",
                IconName::Plus,
                "New terminal",
                Box::new(NewTerminal),
            ),
            button(
                "split-terminal-right",
                IconName::SquareSplitHorizontal,
                "Split to the right",
                Box::new(SplitTerminalRight),
            ),
            button(
                "split-terminal-down",
                IconName::SquareSplitVertical,
                "Split down",
                Box::new(SplitTerminalDown),
            ),
            hide,
        ])
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }
}
