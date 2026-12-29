//! A terminal in the bottom panel. It is only a sample: the backend sends the lines and no process
//! runs. The real terminal will draw the grid of `alacritty_terminal` by an element of its own.

use app_state::AppState;
use domain::{TerminalColor, TerminalId, TerminalLine};
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ui::message;

pub struct TerminalView {
    state: Entity<AppState>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The line being typed and the terminal it belongs to.
    input: String,
    shown: Option<TerminalId>,
    /// How many lines were seen the last time, when there are more it scrolls to the end.
    line_count: usize,
}

impl TerminalView {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this, state, cx| {
            let data = state.read(cx);
            let terminal = data.active_terminal();
            let id = terminal.map(|it| it.id.clone());
            let line_count = terminal.map_or(0, |it| it.lines.len());
            if this.shown != id {
                this.shown = id;
                this.input.clear();
            }
            if this.line_count != line_count {
                this.line_count = line_count;
                this.scroll.scroll_to_bottom();
            }
            cx.notify();
        })
        .detach();
        Self {
            state,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            input: String::new(),
            shown: None,
            line_count: 0,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    fn on_key(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = self.shown.clone() else {
            return;
        };
        let keystroke = &event.keystroke;
        if keystroke.modifiers.platform || keystroke.modifiers.control {
            return;
        }
        match keystroke.key.as_str() {
            "enter" => {
                let line = std::mem::take(&mut self.input);
                self.state.update(cx, |state, cx| {
                    state.write_terminal(terminal, line, cx);
                });
            }
            "backspace" => {
                self.input.pop();
            }
            "space" => self.input.push(' '),
            // The character is in `key_char`, keys the system does not change have it only in
            // `key`.
            key => match (&keystroke.key_char, key.chars().count()) {
                (Some(text), _) => self.input.push_str(text),
                (None, 1) => self.input.push_str(key),
                (None, _) => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }
}

fn color(color: TerminalColor, cx: &App) -> Hsla {
    let theme = cx.theme();
    match color {
        TerminalColor::Plain => theme.foreground,
        TerminalColor::Muted => theme.muted_foreground,
        TerminalColor::Green => theme.green,
        TerminalColor::Blue => theme.blue,
        TerminalColor::Yellow => theme.yellow,
        TerminalColor::Red => theme.red,
        TerminalColor::Magenta => theme.magenta,
    }
}

fn line(line: &TerminalLine, cx: &App) -> Div {
    // An empty line would have no height.
    h_flex().min_h_5().children(line.0.iter().map(|span| {
        div()
            .whitespace_nowrap()
            .text_color(color(span.color, cx))
            .when(span.is_bold, |this| this.font_weight(FontWeight::BOLD))
            .child(span.text.clone())
    }))
}

impl Render for TerminalView {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let Some(terminal) = self.state.read(cx).active_terminal() else {
            return div()
                .p_4()
                .child(message("No terminal is open.", cx))
                .into_any_element();
        };
        let is_focused = self.focus.is_focused(window);
        let cursor = div()
            .w_2()
            .h_4()
            .when(is_focused, |this| this.bg(theme.caret))
            .when(!is_focused, |this| {
                this.border_1().border_color(theme.caret)
            });
        let prompt = h_flex()
            .min_h_5()
            .child(div().text_color(theme.muted_foreground).child("$ "))
            .child(div().whitespace_nowrap().child(self.input.clone()))
            .child(cursor);

        v_flex()
            .id("terminal")
            .size_full()
            .px_3()
            .py_2()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_click(cx.listener(|this, _, window, cx| this.focus(window, cx)))
            .font_family(theme.mono_font_family.clone())
            .text_size(theme.mono_font_size)
            .children(terminal.lines.iter().map(|it| line(it, cx)))
            .child(prompt)
            .into_any_element()
    }
}
