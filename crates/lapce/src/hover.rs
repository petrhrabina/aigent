pub use app_types::hover::HoverData;
use lsp_types::{HoverContents, MarkedString, MarkupKind};

use crate::{
    config::LapceConfig,
    markdown::{
        MarkdownContent, from_marked_string, from_plaintext, parse_markdown,
    },
};

/// What a language server's answer to a hover request shows. The editor calls it through
/// `CommonData::parse_hover`, as the markdown code is above the editor.
pub fn parse_hover_resp(
    hover: lsp_types::Hover,
    config: &LapceConfig,
) -> Vec<MarkdownContent> {
    match hover.contents {
        HoverContents::Scalar(text) => match text {
            MarkedString::String(text) => parse_markdown(&text, 1.8, config),
            MarkedString::LanguageString(code) => parse_markdown(
                &format!("```{}\n{}\n```", code.language, code.value),
                1.8,
                config,
            ),
        },
        HoverContents::Array(array) => array
            .into_iter()
            .map(|t| from_marked_string(t, config))
            .rev()
            .reduce(|mut contents, more| {
                contents.push(MarkdownContent::Separator);
                contents.extend(more);
                contents
            })
            .unwrap_or_default(),
        HoverContents::Markup(content) => match content.kind {
            MarkupKind::PlainText => from_plaintext(&content.value, 1.8, config),
            MarkupKind::Markdown => parse_markdown(&content.value, 1.8, config),
        },
    }
}
