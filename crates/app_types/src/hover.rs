use floem::{
    peniko::kurbo::Rect,
    reactive::{RwSignal, Scope},
    views::editor::id::EditorId,
};
use lsp_types::{HoverContents, MarkedString, MarkupKind};
use rpc::buffer::BufferId;

#[derive(Clone)]
pub struct HoverData {
    pub active: RwSignal<bool>,
    pub offset: RwSignal<usize>,
    pub editor_id: RwSignal<EditorId>,
    /// The file it is of, as a preview's editor takes one after the other.
    pub buffer_id: RwSignal<Option<BufferId>>,
    /// What the hover box shows, as Markdown source: see [`hover_markdown`].
    pub content: RwSignal<String>,
    pub layout_rect: RwSignal<Rect>,
}

impl HoverData {
    pub fn new(cx: Scope) -> Self {
        Self {
            active: cx.create_rw_signal(false),
            offset: cx.create_rw_signal(0),
            content: cx.create_rw_signal(String::new()),
            editor_id: cx.create_rw_signal(EditorId::next()),
            buffer_id: cx.create_rw_signal(None),
            layout_rect: cx.create_rw_signal(Rect::ZERO),
        }
    }
}

/// What separates the parts of a hover answer that has several: a thematic break.
const PART_SEPARATOR: &str = "\n\n---\n\n";

/// A language server's answer to a hover request as Markdown source, which the hover box
/// renders. Plain text is escaped so that it shows as written, a piece of code becomes a
/// fenced code block, and the parts of an answer of several follow each other, the last
/// first, with a line between them.
pub fn hover_markdown(hover: lsp_types::Hover) -> String {
    match hover.contents {
        HoverContents::Scalar(text) => marked_string_markdown(text),
        HoverContents::Array(array) => array
            .into_iter()
            .rev()
            .map(marked_string_markdown)
            .collect::<Vec<_>>()
            .join(PART_SEPARATOR),
        HoverContents::Markup(content) => match content.kind {
            MarkupKind::PlainText => escape_markdown(&content.value),
            MarkupKind::Markdown => content.value,
        },
    }
}

fn marked_string_markdown(text: MarkedString) -> String {
    match text {
        MarkedString::String(text) => text,
        MarkedString::LanguageString(code) => {
            fenced_code(&code.language, &code.value)
        }
    }
}

/// `code` as a fenced code block in `language`, with a fence longer than any run of backticks
/// in the code.
pub(crate) fn fenced_code(language: &str, code: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for character in code.chars() {
        run = if character == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat((longest + 1).max(3));
    let newline = if code.ends_with('\n') { "" } else { "\n" };
    format!("{fence}{language}\n{code}{newline}{fence}")
}

/// Plain text as Markdown source that shows the text as written: punctuation that Markdown
/// gives a meaning is escaped, the line breaks and the indentation are kept.
pub fn escape_markdown(text: &str) -> String {
    // The lines of each paragraph: an empty line ends a paragraph.
    let mut paragraphs: Vec<Vec<String>> = vec![Vec::new()];
    for line in text.lines() {
        if line.trim().is_empty() {
            if paragraphs.last().is_some_and(|lines| !lines.is_empty()) {
                paragraphs.push(Vec::new());
            }
            continue;
        }
        let mut escaped = String::with_capacity(line.len() + 8);
        let indentation = line.len() - line.trim_start().len();
        for character in line[..indentation].chars() {
            // Spaces at the start of a line would be dropped, or make it a code block.
            let width = if character == '\t' { 4 } else { 1 };
            (0..width).for_each(|_| escaped.push('\u{a0}'));
        }
        for character in line[indentation..].trim_end().chars() {
            if character.is_ascii_punctuation() {
                escaped.push('\\');
            }
            escaped.push(character);
        }
        if let Some(lines) = paragraphs.last_mut() {
            lines.push(escaped);
        }
    }
    paragraphs
        .iter()
        .filter(|lines| !lines.is_empty())
        // A backslash at the end of a line is a hard line break.
        .map(|lines| lines.join("\\\n"))
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use lsp_types::{
        Hover, HoverContents, LanguageString, MarkedString, MarkupContent,
        MarkupKind,
    };

    use super::{escape_markdown, fenced_code, hover_markdown};

    fn hover(contents: HoverContents) -> Hover {
        Hover {
            contents,
            range: None,
        }
    }

    #[test]
    fn markdown_answers_are_kept_as_they_are() {
        let markup = hover(HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: "# Title\n\n*text*".to_string(),
        }));
        assert_eq!(hover_markdown(markup), "# Title\n\n*text*");
        let scalar = hover(HoverContents::Scalar(MarkedString::String(
            "some `code`".to_string(),
        )));
        assert_eq!(hover_markdown(scalar), "some `code`");
    }

    #[test]
    fn code_answers_become_fenced_blocks() {
        let code = hover(HoverContents::Scalar(MarkedString::LanguageString(
            LanguageString {
                language: "rust".to_string(),
                value: "fn main() {}".to_string(),
            },
        )));
        assert_eq!(hover_markdown(code), "```rust\nfn main() {}\n```");
        assert_eq!(
            fenced_code("md", "```\nx\n```"),
            "````md\n```\nx\n```\n````"
        );
        assert_eq!(fenced_code("", "x\n"), "```\nx\n```");
    }

    #[test]
    fn the_parts_of_an_answer_follow_each_other_the_last_first() {
        let parts = hover(HoverContents::Array(vec![
            MarkedString::String("first".to_string()),
            MarkedString::LanguageString(LanguageString {
                language: "c".to_string(),
                value: "int x;".to_string(),
            }),
        ]));
        assert_eq!(hover_markdown(parts), "```c\nint x;\n```\n\n---\n\nfirst");
        assert_eq!(hover_markdown(hover(HoverContents::Array(Vec::new()))), "");
    }

    #[test]
    fn plain_text_is_escaped() {
        let plain = hover(HoverContents::Markup(MarkupContent {
            kind: MarkupKind::PlainText,
            value: "# not a *heading*".to_string(),
        }));
        assert_eq!(hover_markdown(plain), "\\# not a \\*heading\\*");
        assert_eq!(
            escape_markdown("a_b <c> [d](e) 1. x"),
            "a\\_b \\<c\\> \\[d\\]\\(e\\) 1\\. x"
        );
        assert_eq!(escape_markdown("told of alpha"), "told of alpha");
    }

    #[test]
    fn plain_text_keeps_its_lines_and_indentation() {
        assert_eq!(escape_markdown("one\ntwo"), "one\\\ntwo");
        assert_eq!(escape_markdown("one\n\ntwo"), "one\n\ntwo");
        assert_eq!(escape_markdown("one\n\n\ntwo\n"), "one\n\ntwo");
        assert_eq!(
            escape_markdown("a\n    b\n\tc"),
            "a\\\n\u{a0}\u{a0}\u{a0}\u{a0}b\\\n\u{a0}\u{a0}\u{a0}\u{a0}c"
        );
        assert_eq!(escape_markdown(""), "");
        assert_eq!(escape_markdown("\n\nx"), "x");
    }
}
