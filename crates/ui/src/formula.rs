//! Formulas in a text as pictures: in a line between `$`, on a line of its own between `$$`.

use gpui_kit::component::ActiveTheme;
use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin, markdown_ast,
};
use gpui_kit::{
    App, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels, SharedString,
    StatefulInteractiveElement, Styled, TestSupportExt, Window, div, img,
};

use crate::diagram::bytes;
use crate::pictures::{Drawn, Source, picture};

/// A formula in a line of text.
pub(crate) struct InlineFormulas;

/// A formula that is a whole paragraph.
pub(crate) struct Formulas;

struct Formula {
    text: SharedString,
    is_display: bool,
}

impl Formula {
    fn node(self, name: &str, source: &str) -> MarkdownNode {
        MarkdownNode::new(name.to_string(), self)
            .text(source.to_string())
            .markdown(source.to_string())
    }

    fn picture(
        &self,
        font_size: Pixels,
        color: Hsla,
        window: &Window,
        cx: &mut App,
    ) -> Option<Drawn> {
        let source = Source::Formula {
            text: self.text.clone(),
            is_display: self.is_display,
            font_size: (f32::from(font_size) * 1000.).round() as u32,
            color: bytes(color),
        };
        picture(source, window, cx)
    }
}

impl MarkdownPlugin for InlineFormulas {
    fn name(&self) -> &str {
        "inline-formula"
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::InlineMath(math) = node else {
            return None;
        };
        let source = cx.node_source(node)?;
        let end = node.position()?.end.offset;
        let is_display = source.starts_with("$$");
        if !is_display && !is_formula(source, cx.source().get(end..)?) {
            return None;
        }
        let text = SharedString::from(math.value.trim().to_string());
        Some(Formula { text, is_display }.node(self.name(), source))
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let formula = node.data::<Formula>()?;
        let color = context.text_style().color;
        // Until it is ready, and when it is none, its source is shown.
        let picture = formula
            .picture(context.font_size(), color, window, cx)?
            .ok()?;
        let image = img(picture.image).w(picture.width).h(picture.height);
        Some(InlineElement::new(image).with_baseline(picture.baseline))
    }
}

impl MarkdownPlugin for Formulas {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "formula"
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let value = match node {
            markdown_ast::Node::Math(math) => &math.value,
            // On one line it is a paragraph for the parser.
            markdown_ast::Node::Paragraph(paragraph) => {
                match paragraph.children.as_slice() {
                    [only @ markdown_ast::Node::InlineMath(math)]
                        if cx.node_source(only)?.starts_with("$$") =>
                    {
                        &math.value
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        let formula = Formula {
            text: SharedString::from(value.trim().to_string()),
            is_display: true,
        };
        Some(formula.node(self.name(), cx.node_source(node)?))
    }

    fn render(
        &self,
        node: &MarkdownNode,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let place = node.source_range().map_or(0, |range| range.start);
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let drawn = node
            .data::<Formula>()
            .and_then(|it| it.picture(font_size, style.color, window, cx));
        let row = div()
            .id(("formula", place))
            .test_support()
            .w_full()
            .py_1()
            .overflow_x_scroll()
            .restrict_scroll_to_axis();
        match drawn {
            Some(Ok(picture)) => row.child(
                img(picture.image)
                    .flex_shrink_0()
                    .w(picture.width)
                    .h(picture.height),
            ),
            Some(Err(_)) | None => row
                .font_family(cx.theme().mono_font_family.clone())
                .child(node.as_text().to_string()),
        }
    }
}

/// Two prices in a sentence are no formula: `it cost $5 and then $10`. The same rule as in Pandoc, `rest`
/// is what follows.
fn is_formula(source: &str, rest: &str) -> bool {
    let inside = source.trim_matches('$');
    !inside.is_empty()
        && inside.trim() == inside
        && !rest.starts_with(|letter: char| letter.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::is_formula;

    #[test]
    fn prices_are_no_formula() {
        assert!(is_formula("$x + 1$", ", so"));
        assert!(is_formula("$x$", ""));
        assert!(!is_formula("$5 and then $", "10"));
        assert!(!is_formula("$5-$", "10"));
        assert!(!is_formula("$ x$", ""));
        assert!(!is_formula("$$", ""));
    }
}
