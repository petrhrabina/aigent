//! The terminals in the bottom panel: [`TerminalPanels`] has their tabs and splits, [`TerminalView`] is
//! one of them.

mod colors;
mod grid;
mod keys;
mod panels;
mod screen;

use std::sync::Arc;

use alacritty_terminal::grid::Scroll;
use alacritty_terminal::selection::SelectionType;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::dock::{
    BasePanel, Panel, PanelEvent, PanelInfo, PanelState,
};
use gpui_kit::component::{ActiveTheme, Icon, Sizable, h_flex, input, v_flex};
use gpui_kit::{
    Action, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Render, Role,
    ScrollEvent, SharedString, StatefulInteractiveElement, Styled, Subscription,
    TestSupportExt, Window, actions, div, px,
};
use serde_json::json;
use settings::Settings;
use terminal::{Id, Phase, Program, Size, Terminal, TerminalEvent, Terminals};
use window::WindowState;

use keys::{keys_for, scroll_for, wheel_keys};
use screen::Place;

pub use panels::TerminalPanels;

actions!(
    terminal,
    [
        /// A new shell in a tab.
        NewTerminal,
        /// A new shell next to the one the user is in.
        SplitTerminalRight,
        /// A new shell below the one the user is in.
        SplitTerminalDown,
        CloseTerminal,
        NextTerminal,
        PreviousTerminal,
        /// Copies the selected text.
        Copy,
        Paste,
    ]
);

/// The context of the keys that hold only in a terminal.
const CONTEXT: &str = "Terminal";

/// The name of the panel in a saved layout.
const PANEL: &str = "terminal";

/// A longer title is cut.
const TITLE_WIDTH: Pixels = px(200.);

pub struct TerminalView {
    state: Entity<WindowState>,
    terminals: Entity<Terminals>,
    id: Id,
    terminal: Entity<Terminal>,
    focus: FocusHandle,
    /// Whether it is the selected tab of its group.
    is_active: bool,
    /// Where the cells were drawn the last time.
    place: Option<Place>,
    is_selecting: bool,
    /// The part of a line that the wheel has moved by.
    scrolled: f32,
    _watches: [Subscription; 4],
}

impl TerminalView {
    pub(crate) fn settings(&self, cx: &App) -> Arc<Settings> {
        self.state.read(cx).settings(cx).clone()
    }

    fn new(
        state: Entity<WindowState>,
        terminals: Entity<Terminals>,
        id: Id,
        terminal: Entity<Terminal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let watches = [
            // Its name or its end.
            cx.observe(&terminal, |_, _, cx| cx.notify()),
            cx.subscribe(&terminal, |this, _, event: &TerminalEvent, cx| {
                // The tab of a hidden one is drawn too, but no new output is seen by it.
                if *event == TerminalEvent::Screen && this.is_active {
                    cx.notify();
                }
            }),
            cx.on_focus_in(&focus, window, |this, _, cx| {
                this.focus_changed(true, cx);
            }),
            cx.on_focus_out(&focus, window, |this, _, _, cx| {
                this.focus_changed(false, cx);
            }),
        ];
        Self {
            state,
            terminals,
            id,
            terminal,
            focus,
            is_active: false,
            place: None,
            is_selecting: false,
            scrolled: 0.,
            _watches: watches,
        }
    }

    fn id(&self) -> Id {
        self.id
    }

    fn terminal(&self) -> &Entity<Terminal> {
        &self.terminal
    }

    fn focus_changed(&mut self, is_focused: bool, cx: &mut Context<Self>) {
        self.terminal
            .update(cx, |terminal, _| terminal.focus_changed(is_focused));
        if is_focused {
            self.terminals
                .update(cx, |terminals, cx| terminals.select(self.id, cx));
        }
        cx.notify();
    }

    /// Takes the focus. The state is told at once, the event of the focus comes only with the next frame.
    fn come_to(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.terminals
            .update(cx, |terminals, cx| terminals.select(self.id, cx));
    }

    /// Is called while it is drawn, so the state is told of another size right after.
    fn placed(&mut self, place: Place, size: Size, cx: &mut Context<Self>) {
        self.place = Some(place);
        if self.terminal.read(cx).size() != Some(size) {
            let (terminals, id) = (self.terminals.clone(), self.id);
            let shell = chosen_shell(&self.settings(cx));
            cx.defer(move |cx| {
                terminals.update(cx, |it, cx| it.fit(id, size, shell, cx));
            });
            // The first size changes nothing that would draw it, and another one moves the text.
            let this = cx.entity();
            cx.defer(move |cx| this.update(cx, |_, cx| cx.notify()));
        }
    }

    fn on_key(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = self.terminal.read(cx).screen().mode();
        if let Some(scroll) = scroll_for(&event.keystroke, mode) {
            self.terminal.update(cx, |it, cx| it.scroll(scroll, cx));
        } else if let Some(keys) = keys_for(&event.keystroke, mode) {
            self.terminal.update(cx, |it, cx| it.write(&keys, cx));
        } else {
            return;
        }
        cx.stop_propagation();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let selected = self.terminal.read(cx).screen().selected();
        if let Some(text) = selected {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        if let Some(text) = text {
            self.terminal.update(cx, |it, cx| it.paste(&text, cx));
        }
    }

    // The mouse

    fn is_selecting(&self) -> bool {
        self.is_selecting
    }

    fn press(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.come_to(window, cx);
        let Some(place) = self.place else {
            return;
        };
        let spot = place.spot(event.position);
        self.is_selecting = true;
        self.terminal.update(cx, |terminal, cx| {
            if event.modifiers.shift {
                return terminal.extend_selection(spot, cx);
            }
            let kind = match event.click_count {
                0 | 1 => SelectionType::Simple,
                2 => SelectionType::Semantic,
                _ => SelectionType::Lines,
            };
            terminal.select(spot, kind, cx);
        });
    }

    fn drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        // The button was let go outside of the window.
        if event.pressed_button != Some(MouseButton::Left) {
            return self.release();
        }
        let Some(place) = self.place else {
            return;
        };
        let spot = place.spot(event.position);
        self.terminal.update(cx, |terminal, cx| {
            // Beyond the edge it goes on in the history.
            let lines = terminal.size().map_or(0, |size| size.lines);
            let last = i32::try_from(lines).unwrap_or(i32::MAX);
            if spot.line < 0 {
                terminal.scroll(Scroll::Delta(1), cx);
            } else if spot.line >= last {
                terminal.scroll(Scroll::Delta(-1), cx);
            }
            terminal.extend_selection(spot, cx);
        });
    }

    fn release(&mut self) {
        self.is_selecting = false;
    }

    fn wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(place) = self.place else {
            return;
        };
        let height = place.cell.height;
        self.scrolled += event.delta.pixel_delta(height).y / height;
        let lines = self.scrolled.trunc();
        self.scrolled -= lines;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "it is a whole number, and one move of the wheel is not of billions of lines"
        )]
        let lines = lines as i32;
        if lines == 0 {
            return;
        }
        self.terminal.update(cx, |terminal, cx| {
            let mode = terminal.screen().mode();
            match wheel_keys(lines, mode) {
                Some(keys) => terminal.write(&keys, cx),
                None => terminal.scroll(Scroll::Delta(lines), cx),
            }
        });
    }

    // How it looks

    fn name(&self, cx: &App) -> SharedString {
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

/// The shell from the settings, `None` is that of the login.
fn chosen_shell(settings: &Settings) -> Option<Program> {
    let terminal = &settings.terminal;
    (!terminal.shell.trim().is_empty()).then(|| Program {
        path: terminal.shell.clone(),
        arguments: terminal.shell_arguments.clone(),
    })
}

impl Render for TerminalView {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_focused = self.focus.is_focused(window);
        v_flex()
            .id("terminal")
            .test_support()
            .size_full()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste(cx)))
            // The menu of the application has one Copy and Paste for all, that of the text fields.
            .on_action(cx.listener(|this, _: &input::Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &input::Paste, _, cx| this.paste(cx)))
            .on_key_down(cx.listener(Self::on_key))
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .py_1()
                    .child(screen::screen(cx.entity(), is_focused)),
            )
            .children(self.end(cx))
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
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

    fn zoomable(&self, _: &App) -> bool {
        false
    }

    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.is_active = active;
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
