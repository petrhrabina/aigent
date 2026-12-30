//! Markdown of the chat and of pages: the `TextView` of the kit with what it does not know by itself.

use std::sync::LazyLock;

use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode,
    MarkdownParseContext, MarkdownPlugin, TextView, TextViewState, markdown_ast,
};
use gpui_kit::component::{ActiveTheme, v_flex};
use gpui_kit::{App, Div, Entity, FontWeight, ParentElement, Styled, Window, div};

use crate::diagram::Diagrams;
use crate::formula::{Formulas, InlineFormulas};

/// Alerts by the syntax of GitHub, `> [!NOTE]`.
const ALERTS: [(&str, &str); 5] = [
    ("note", "Note"),
    ("tip", "Tip"),
    ("important", "Important"),
    ("warning", "Warning"),
    ("caution", "Caution"),
];

/// One for all texts, a new one would be parsed anew.
static EXTENSIONS: LazyLock<MarkdownExtensions> = LazyLock::new(|| {
    let extensions = MarkdownExtensions::default()
        .plugin(Diagrams)
        .plugin(Formulas)
        .plugin(InlineFormulas)
        .plugin(UnknownTags);
    ALERTS
        .into_iter()
        .fold(extensions, |extensions, (name, title)| {
            extensions.block_surface(name, move |_, cx| alert(name, title, cx))
        })
});

/// The text can be selected, and has diagrams, formulas and alerts.
pub fn markdown(state: &Entity<TextViewState>) -> TextView {
    TextView::new(state)
        .selectable(true)
        .markdown_extensions(EXTENSIONS.clone())
}

fn alert(name: &str, title: &'static str, cx: &App) -> Div {
    let theme = cx.theme();
    let color = match name {
        "tip" => theme.success,
        "important" => theme.magenta,
        "warning" => theme.warning,
        "caution" => theme.danger,
        _ => theme.info,
    };
    v_flex()
        .w_full()
        .pl_3()
        .py_1()
        .border_l_2()
        .border_color(color)
        .child(
            div()
                .pb_1()
                .text_color(color)
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
}

/// `Vec<String>` outside of code is a tag of HTML for the parser, and the kit leaves one it does not know
/// out. Here it stays as it was written.
struct UnknownTags;

/// What is left to the kit, though it does not draw all of them.
const TAGS: [&str; 68] = [
    "a",
    "abbr",
    "article",
    "aside",
    "b",
    "big",
    "blockquote",
    "br",
    "caption",
    "center",
    "cite",
    "code",
    "col",
    "dd",
    "del",
    "details",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "font",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
    "main",
    "mark",
    "nav",
    "ol",
    "p",
    "picture",
    "pre",
    "q",
    "s",
    "samp",
    "section",
    "small",
    "span",
    "strike",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "tt",
    "u",
    "ul",
    "var",
    "wbr",
];

impl MarkdownPlugin for UnknownTags {
    fn name(&self) -> &'static str {
        "unknown-tag"
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        _: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::Html(html) = node else {
            return None;
        };
        is_unknown(&html.value).then(|| {
            MarkdownNode::new(self.name().to_string(), ())
                .text(html.value.clone())
                .markdown(html.value.clone())
        })
    }

    /// Nothing to draw, so its text is shown.
    fn render_inline(
        &self,
        _: &MarkdownNode,
        _: &InlineRenderContext,
        _: &mut Window,
        _: &mut App,
    ) -> Option<InlineElement> {
        None
    }
}

fn is_unknown(tag: &str) -> bool {
    let name = tag.trim_start_matches(['<', '/']);
    let end = name.find(|letter: char| !letter.is_ascii_alphanumeric());
    let name = &name[..end.unwrap_or(name.len())];
    // A comment has no name.
    !name.is_empty() && !TAGS.contains(&name.to_ascii_lowercase().as_str())
}

#[cfg(test)]
mod tests {
    use super::is_unknown;

    #[test]
    fn only_tags_of_html_are_left_to_the_kit() {
        for tag in ["<String>", "</T>", "<your-name>", "<K, V>"] {
            assert!(is_unknown(tag), "{tag}");
        }
        for tag in ["<br>", "<br/>", "</B>", "<a href=\"x\">", "<!-- x -->"] {
            assert!(!is_unknown(tag), "{tag}");
        }
    }
}
