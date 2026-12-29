//! The single rows of the transcript of a conversation.

use std::time::Duration;

use domain::{MessageContent, Tool, ToolCall};
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable,
    alert::Alert,
    h_flex,
    marker::{Marker, MarkerContent, MarkerLoadingStyle},
    spinner::Spinner,
    text::TextView,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ui::{code, message, seconds};

use crate::ThreadView;
use crate::rows::Row;

/// After this long a running tool shows how long it has been running.
const LONG: Duration = Duration::from_secs(10);

impl ThreadView {
    pub(crate) fn row(&self, ix: usize, cx: &Context<Self>) -> AnyElement {
        // The list is drawn after the data have changed, so the row need not exist any more.
        match self.rows.get(ix) {
            Some(Row::Message(ix)) => self.message(*ix, cx),
            Some(Row::Steps {
                turn,
                count,
                is_open,
            }) => self.steps(*turn, *count, *is_open, cx),
            Some(Row::Working) => div()
                .px_3()
                .child(
                    Marker::new()
                        .loading(true)
                        .with_loading_style(MarkerLoadingStyle::Shimmer)
                        .content(MarkerContent::new().text("Working…")),
                )
                .into_any_element(),
            None => Empty.into_any_element(),
        }
    }

    fn message(&self, ix: usize, cx: &Context<Self>) -> AnyElement {
        let Some(item) = self.messages.get(ix) else {
            return Empty.into_any_element();
        };
        match &item.content {
            MessageContent::User(text) => div()
                .w_full()
                .px_3()
                .py_2()
                .rounded(cx.theme().radius)
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().secondary)
                .text_sm()
                .child(text.clone())
                .into_any_element(),
            MessageContent::Assistant(text) => div()
                .w_full()
                .px_3()
                .text_sm()
                .child(
                    TextView::markdown(("message", ix), text.clone())
                        .selectable(true),
                )
                .into_any_element(),
            MessageContent::Tool(tool) => self.tool(ix, tool, cx),
            MessageContent::Error(text) => {
                Alert::error(("message", ix), text.clone())
                    .title("The thread failed")
                    .into_any_element()
            }
            MessageContent::Stopped => div()
                .px_3()
                .child(message("Stopped by you", cx))
                .into_any_element(),
        }
    }

    fn steps(
        &self,
        turn: usize,
        count: usize,
        is_open: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let label = if count == 1 {
            "1 step".to_string()
        } else {
            format!("{count} steps")
        };
        h_flex()
            .id(("steps", turn))
            .test_support()
            .w_full()
            .gap_2()
            .px_3()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .cursor_pointer()
            .hover(|this| this.text_color(cx.theme().foreground))
            .child(Icon::new(chevron(is_open)).small())
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.note(
                    "toggle steps",
                    format!("message {turn}, {}", !is_open),
                    cx,
                );
                if !this.open_turns.remove(&turn) {
                    this.open_turns.insert(turn);
                }
                this.update_rows(cx);
            }))
            .into_any_element()
    }

    /// A tool on one row, a click shows its output below it.
    fn tool(&self, ix: usize, tool: &ToolCall, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let is_open = self.open_tools.contains(&ix);
        // For the other tools the name is the first word of the input.
        let (name, input) = match tool.tool {
            Tool::Other => tool.input.split_once(' ').unwrap_or((&tool.input, "")),
            known => (known.name(), tool.input.as_str()),
        };
        let icon = match name {
            "Bash" => Icon::new(IconName::SquareTerminal),
            "Grep" | "Glob" => Icon::new(IconName::Search),
            "Read" => Icon::new(assets::IconName::FileText),
            "Edit" | "Write" => Icon::new(assets::IconName::Pencil),
            _ => Icon::new(assets::IconName::Wrench),
        };
        // Without an output the tool either runs or waits for a permission.
        let is_running = tool.output.is_none() && self.is_working;

        let line = h_flex()
            .id(("tool", ix))
            .test_support()
            .w_full()
            .h_8()
            .gap_2()
            .px_3()
            .cursor_pointer()
            .child(icon.small().text_color(theme.muted_foreground))
            .child(div().flex_shrink_0().text_sm().child(name.to_string()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(input.to_string()),
            )
            .when(is_running && tool.elapsed >= LONG, |this| {
                this.child(message(seconds(tool.elapsed), cx))
            })
            .when(is_running, |this| this.child(Spinner::new().xsmall()))
            .when(tool.is_error, |this| {
                this.child(
                    Icon::new(IconName::Close).small().text_color(theme.danger),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.note("toggle tool", format!("message {ix}, {}", !is_open), cx);
                if !this.open_tools.remove(&ix) {
                    this.open_tools.insert(ix);
                }
                this.remeasure_message(ix, cx);
            }));

        v_flex()
            .w_full()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted)
            .child(line)
            .when(is_open, |this| {
                this.child(
                    v_flex()
                        .id(("output", ix))
                        .w_full()
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .gap_2()
                        .p_3()
                        .border_t_1()
                        .border_color(theme.border)
                        .bg(theme.background)
                        .text_sm()
                        // A long command is cut off on the row.
                        .child(code(format!("input-{ix}"), "text", input))
                        .child(match &tool.output {
                            Some(output) => {
                                code(format!("output-{ix}"), &tool.language, output)
                                    .into_any_element()
                            }
                            None => message("There is no output yet.", cx),
                        }),
                )
            })
            .into_any_element()
    }
}

pub fn chevron(is_open: bool) -> IconName {
    if is_open {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    }
}
