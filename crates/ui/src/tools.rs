//! The call of a tool: a row with the time and the input, expanded also the output.

use gpui_kit::component::{
    ActiveTheme, StyledExt, accordion::AccordionItem, h_flex, text::TextView,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, Div, IntoElement, ParentElement, SharedString, Styled, div, px,
};
use workflow::{Tool, ToolCall};

use crate::format::{seconds, short_number, tool_color};

pub fn tool_dot(tool: Tool, cx: &App) -> Div {
    div()
        .size_2()
        .flex_shrink_0()
        .rounded_full()
        .bg(tool_color(tool, cx))
}

/// Fills an item of an accordion. `id` has to be unique on the page.
pub fn tool_item(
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

/// Code with highlighting. Markdown of the kit does it by itself.
pub fn code(id: String, language: &str, text: &str) -> TextView {
    // The fence has to be longer than the longest row of backticks in the text.
    let longest = text
        .split(|character| character != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    TextView::markdown(
        SharedString::from(id),
        format!("{fence}{language}\n{text}\n{fence}"),
    )
    .selectable(true)
}
