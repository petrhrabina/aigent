//! A block of Mermaid in a text as a picture.

use gpui_kit::component::text::{
    MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast,
};
use gpui_kit::component::{ActiveTheme, v_flex};
use gpui_kit::{
    App, Hsla, InteractiveElement, IntoElement, ParentElement, Rgba, SharedString,
    StatefulInteractiveElement, Styled, TestSupportExt, Window, div, img,
};
use mermaid::{Color, RenderOptions};

use crate::pictures::{Source, picture};
use crate::{code, message};

pub(crate) struct Diagrams;

struct Diagram(SharedString);

impl MarkdownPlugin for Diagrams {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &'static str {
        "diagram"
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::Code(block) = node else {
            return None;
        };
        let source = cx.node_source(node)?;
        if block.lang.as_deref() != Some("mermaid") || !is_closed(source) {
            return None;
        }
        let text = SharedString::from(block.value.clone());
        Some(
            MarkdownNode::new(self.name().to_string(), Diagram(text.clone()))
                .text(text)
                .markdown(source.to_string()),
        )
    }

    fn render(
        &self,
        node: &MarkdownNode,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let text = node.data::<Diagram>().map_or_else(
            || SharedString::from(node.as_text().to_string()),
            |diagram| diagram.0.clone(),
        );
        let asked = Source::Diagram {
            text: text.clone(),
            options: Box::new(options(cx)),
        };
        let place = node.source_range().map_or(0, |range| range.start);
        let source = |text: &str| code(format!("diagram-{place}"), "mermaid", text);
        match picture(asked, window, cx) {
            // It scrolls in its place: made smaller, a wide one could not be read.
            Some(Ok(picture)) => div()
                .id(("diagram", place))
                .test_support()
                .w_full()
                .py_2()
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .child(
                    img(picture.image)
                        .flex_shrink_0()
                        .w(picture.width)
                        .h(picture.height),
                )
                .into_any_element(),
            Some(Err(reason)) => v_flex()
                .id(("diagram-failed", place))
                .test_support()
                .w_full()
                .gap_1()
                .child(source(&text))
                .child(message(
                    format!("The diagram cannot be drawn: {reason}"),
                    cx,
                ))
                .into_any_element(),
            None => source(&text).into_any_element(),
        }
    }
}

/// While Claude is writing the diagram, it stays as code.
fn is_closed(block: &str) -> bool {
    let block = block.trim();
    let mark = block.chars().next().unwrap_or('`');
    let length = block.len() - block.trim_start_matches(mark).len();
    let mut lines = block.lines();
    let last = lines.next_back().unwrap_or_default().trim();
    lines.next().is_some()
        && last.len() >= length
        && last.chars().all(|letter| letter == mark)
}

fn options(cx: &App) -> RenderOptions {
    let theme = cx.theme();
    let base = if theme.is_dark() {
        RenderOptions::dark()
    } else {
        RenderOptions::light()
    };
    RenderOptions {
        background: color(theme.background),
        foreground: color(theme.foreground),
        line: color(theme.muted_foreground),
        node_fill: color(theme.muted),
        accent: color(theme.link),
        ..base
    }
}

fn color(color: Hsla) -> Color {
    let [r, g, b, _] = bytes(color);
    Color::rgb(r, g, b)
}

/// Red, green, blue and alpha.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a part of a colour is from zero to one"
)]
pub(crate) fn bytes(color: Hsla) -> [u8; 4] {
    let color = Rgba::from(color);
    [color.r, color.g, color.b, color.a].map(|part| (part * 255.).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::is_closed;

    #[test]
    fn only_a_finished_block_is_drawn() {
        for (block, expected) in [
            ("```mermaid\nflowchart LR\n```", true),
            ("```mermaid\nflowchart LR\n````", true),
            ("~~~mermaid\nflowchart LR\n~~~\n", true),
            ("  ```mermaid\n  flowchart LR\n  ```", true),
            ("```mermaid", false),
            ("```mermaid\n", false),
            ("```mermaid\nflowchart LR", false),
            ("````mermaid\nflowchart LR\n```", false),
            ("```mermaid\nflowchart LR\n``", false),
        ] {
            assert_eq!(is_closed(block), expected, "{block}");
        }
    }
}
