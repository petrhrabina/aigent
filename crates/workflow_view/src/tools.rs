//! What an agent did in a run: a row for each tool with the time and the input, expanded also the
//! output. And the colours and the tokens of agents.

use gpui_kit::component::{
    ActiveTheme, StyledExt, accordion::AccordionItem, h_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{App, Div, Hsla, IntoElement, ParentElement, Styled, div, px};
use ui::{code, seconds, short_number};
use workflow::{Tokens, Tool, ToolCall};

/// The input, the output and the tokens of the cache, such as `31k / 12k / 103k`.
pub(crate) fn tokens(tokens: Tokens) -> String {
    [tokens.input, tokens.output, tokens.cached]
        .map(short_number)
        .join(" / ")
}

/// Those of one step differ, there are often more of them at once.
pub(crate) fn agent_color(ix: usize, cx: &App) -> Hsla {
    let theme = cx.theme();
    let colors = [
        theme.blue,
        theme.cyan,
        theme.green,
        theme.magenta,
        theme.yellow,
    ];
    colors[ix % colors.len()]
}

pub(crate) fn tool_color(tool: Tool, cx: &App) -> Hsla {
    let theme = cx.theme();
    match tool {
        Tool::Read => theme.foreground,
        Tool::Grep => theme.muted_foreground,
        Tool::Bash => theme.red,
        Tool::StructuredOutput => theme.green,
        Tool::Other => theme.blue,
    }
}

pub(crate) fn tool_dot(tool: Tool, cx: &App) -> Div {
    div()
        .size_2()
        .flex_shrink_0()
        .rounded_full()
        .bg(tool_color(tool, cx))
}

/// Fills an item of an accordion. `id` has to be unique on the page.
pub(crate) fn tool_item(
    item: AccordionItem,
    tool: &ToolCall,
    id: String,
    is_open: bool,
    cx: &App,
) -> AccordionItem {
    let muted = cx.theme().muted_foreground;
    let size = match &tool.output {
        Some(output) => format!(
            "{} · {} ch",
            seconds(tool.elapsed),
            short_number(output.chars().count() as u64)
        ),
        None => "running".to_string(),
    };

    item.open(is_open)
        .accessibility_label(format!("{} {}", tool.tool.name(), tool.input))
        .title(
            h_flex()
                .w_full()
                .gap_2()
                .text_xs()
                .child(
                    div()
                        .w(px(52.))
                        .flex_shrink_0()
                        .text_color(muted)
                        .whitespace_nowrap()
                        .child(seconds(tool.start)),
                )
                .child(tool_dot(tool.tool, cx))
                .child(div().flex_shrink_0().child(tool.tool.name()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_normal()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_color(muted)
                        .child(tool.input.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_normal()
                        .text_color(muted)
                        .child(size),
                ),
        )
        .when(is_open, |item| {
            item.child(match &tool.output {
                Some(output) => code(id, &tool.language, output).into_any_element(),
                None => div().child("Waiting for the output…").into_any_element(),
            })
        })
}
