//! The HTML that Markdown documents contain.
//!
//! pulldown-cmark hands raw HTML over as text. This module splits it into
//! tags and text ([`tokenize`]) and says what each element is ([`element`]);
//! the builder in [`crate::parser`] turns them into the same blocks and
//! inlines as Markdown syntax. There is no styling and no scripting: elements
//! either have a meaning in the block model, are dropped with their content
//! (scripts, styles), or only contribute their content.

use std::ops::Range;

use pulldown_cmark::{Event, Parser};

use crate::model::{Alignment, Length, TextStyle};

/// The most rows or columns a table cell can take.
const MAX_CELL_SPAN: usize = 1000;

/// An opening tag.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OpenTag {
    /// The element name in lower case.
    pub name: String,
    /// The attributes: lower-case names and decoded values.
    attributes: Vec<(String, String)>,
}

impl OpenTag {
    /// The value of an attribute; empty for one written without a value.
    pub(crate) fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(attribute, _)| attribute == name)
            .map(|(_, value)| value.as_str())
    }

    /// The value of an attribute, unless it is missing or blank.
    pub(crate) fn non_blank(&self, name: &str) -> Option<String> {
        self.attribute(name)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    }

    /// The horizontal alignment the element gives to its content.
    pub(crate) fn alignment(&self) -> Alignment {
        if self.name == "center" {
            return Alignment::Center;
        }
        match self.attribute("align").map(str::to_ascii_lowercase) {
            Some(align) if align == "left" => Alignment::Left,
            Some(align) if align == "center" || align == "middle" => {
                Alignment::Center
            }
            Some(align) if align == "right" => Alignment::Right,
            _ => Alignment::None,
        }
    }

    /// The `colspan` or `rowspan` of a table cell. 0 is how HTML writes "all that
    /// is left" of the rows.
    pub(crate) fn cell_span(&self, name: &str) -> usize {
        let value = self.attribute(name).unwrap_or_default().trim_start();
        let digits = span_of(value, |c| c.is_ascii_digit());
        match value[..digits].parse() {
            Ok(0) if name == "rowspan" => MAX_CELL_SPAN,
            Ok(span) => usize::clamp(span, 1, MAX_CELL_SPAN),
            Err(_) => 1,
        }
    }

    /// The `width` or `height` of an image. As in browsers, what follows the
    /// number does not count (`200px`, and the `/` of `width=200/>`).
    pub(crate) fn length(&self, name: &str) -> Option<Length> {
        let value = self.attribute(name)?.trim_start();
        let digits = span_of(value, |c| c.is_ascii_digit() || c == '.');
        let number: f32 = value[..digits].parse().ok()?;
        if number <= 0.0 || !number.is_finite() {
            return None;
        }
        Some(if value[digits..].starts_with('%') {
            Length::Percent(number)
        } else {
            Length::Pixels(number)
        })
    }
}

/// A piece of HTML.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Token {
    Open(OpenTag),
    /// A closing tag with the element name in lower case.
    Close(String),
    /// Text as written, with character references.
    Text,
}

/// What an element means in the block model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Element {
    Emphasis,
    Strong,
    Strikethrough,
    Styled(TextStyle),
    /// Code, keyboard input and program output.
    Code,
    Link,
    Image,
    LineBreak,
    Rule,
    Heading(u8),
    Paragraph,
    /// A block without a meaning of its own.
    Division,
    /// The term of a description list.
    Term,
    Details,
    Summary,
    List {
        ordered: bool,
    },
    Item,
    Quote,
    Preformatted,
    Table,
    /// `thead` (`true`), `tbody` or `tfoot`.
    TableSection {
        head: bool,
    },
    TableRow,
    TableCell {
        header: bool,
    },
    Caption,
    /// Not shown, and neither is its content.
    Hidden,
    /// Only its content is shown.
    Transparent,
    /// Not an HTML element: the tag is text (`Vec<String>`).
    Unknown,
}

impl Element {
    /// Whether the element is part of a line of text.
    pub(crate) fn is_inline(self) -> bool {
        matches!(
            self,
            Element::Emphasis
                | Element::Strong
                | Element::Strikethrough
                | Element::Styled(_)
                | Element::Code
                | Element::Link
                | Element::Image
                | Element::LineBreak
                | Element::Hidden
                | Element::Transparent
                | Element::Unknown
        )
    }

    /// Whether the element belongs to the structure of a table.
    pub(crate) fn is_table_part(self) -> bool {
        matches!(
            self,
            Element::Table
                | Element::TableSection { .. }
                | Element::TableRow
                | Element::TableCell { .. }
                | Element::Caption
        )
    }
}

/// What the element with the given lower-case name means.
pub(crate) fn element(name: &str) -> Element {
    match name {
        "em" | "i" | "cite" | "dfn" | "var" => Element::Emphasis,
        "strong" | "b" => Element::Strong,
        "del" | "s" | "strike" => Element::Strikethrough,
        "ins" | "u" => Element::Styled(TextStyle::Underline),
        "mark" => Element::Styled(TextStyle::Highlight),
        "small" | "sub" | "sup" => Element::Styled(TextStyle::Small),
        "code" | "kbd" | "samp" | "tt" => Element::Code,
        "a" => Element::Link,
        "img" => Element::Image,
        "br" => Element::LineBreak,
        "hr" => Element::Rule,
        "h1" => Element::Heading(1),
        "h2" => Element::Heading(2),
        "h3" => Element::Heading(3),
        "h4" => Element::Heading(4),
        "h5" => Element::Heading(5),
        "h6" => Element::Heading(6),
        "p" => Element::Paragraph,
        "address" | "article" | "aside" | "body" | "center" | "dd" | "div"
        | "dl" | "fieldset" | "figcaption" | "figure" | "footer" | "form"
        | "header" | "hgroup" | "html" | "legend" | "main" | "nav" | "search"
        | "section" => Element::Division,
        "dt" => Element::Term,
        "details" => Element::Details,
        "summary" => Element::Summary,
        "ul" | "menu" => Element::List { ordered: false },
        "ol" => Element::List { ordered: true },
        "li" => Element::Item,
        "blockquote" => Element::Quote,
        "pre" => Element::Preformatted,
        "table" => Element::Table,
        "thead" => Element::TableSection { head: true },
        "tbody" | "tfoot" => Element::TableSection { head: false },
        "tr" => Element::TableRow,
        "th" => Element::TableCell { header: true },
        "td" => Element::TableCell { header: false },
        "caption" => Element::Caption,
        "canvas" | "head" | "iframe" | "math" | "noembed" | "noframes"
        | "object" | "script" | "select" | "style" | "svg" | "template"
        | "textarea" | "title" => Element::Hidden,
        "abbr" | "area" | "audio" | "base" | "bdi" | "bdo" | "big" | "button"
        | "col" | "colgroup" | "data" | "datalist" | "embed" | "font" | "input"
        | "label" | "link" | "map" | "meta" | "meter" | "noscript" | "output"
        | "param" | "picture" | "progress" | "q" | "rb" | "rp" | "rt" | "rtc"
        | "ruby" | "slot" | "source" | "span" | "time" | "track" | "video"
        | "wbr" => Element::Transparent,
        _ => Element::Unknown,
    }
}

/// Elements whose content is text up to their closing tag.
fn is_raw_text(name: &str) -> bool {
    matches!(
        name,
        "iframe"
            | "noembed"
            | "noframes"
            | "script"
            | "style"
            | "textarea"
            | "title"
    )
}

/// Splits HTML into tokens with their byte ranges. Comments, declarations and
/// processing instructions are left out. Text that only looks like a tag, or
/// a tag that never ends, is text.
pub(crate) fn tokenize(html: &str) -> Vec<(Token, Range<usize>)> {
    let mut tokens = Vec::new();
    let mut text_start = 0;
    let mut at = 0;
    while let Some(found) = html[at..].find('<') {
        let start = at + found;
        let rest = &html[start..];
        let (token, end) = if rest.starts_with("<!--") {
            (None, end_after(html, start + 4, "-->"))
        } else if rest.starts_with("<![CDATA[") {
            (None, end_after(html, start, "]]>"))
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            (None, end_after(html, start, ">"))
        } else if let Some(name) = rest.strip_prefix("</").and_then(tag_name) {
            let end = end_after(html, start, ">");
            (Some(Token::Close(name.to_ascii_lowercase())), end)
        } else if tag_name(&rest[1..]).is_some() {
            match open_tag(html, start) {
                Some((tag, end)) => (Some(Token::Open(tag)), end),
                // The end was reached inside the tag: all of it is text.
                None => break,
            }
        } else {
            at = start + 1;
            continue;
        };
        if text_start < start {
            tokens.push((Token::Text, text_start..start));
        }
        at = end;
        text_start = end;
        let raw_text = match &token {
            Some(Token::Open(tag)) if is_raw_text(&tag.name) => {
                Some(tag.name.clone())
            }
            _ => None,
        };
        if let Some(token) = token {
            tokens.push((token, start..end));
        }
        if let Some(name) = raw_text {
            at = raw_text_end(html, end, &name);
        }
    }
    if text_start < html.len() {
        tokens.push((Token::Text, text_start..html.len()));
    }
    tokens
}

/// The offset after the first `pattern` at or after `from`, or the end.
fn end_after(html: &str, from: usize, pattern: &str) -> usize {
    html[from..]
        .find(pattern)
        .map_or(html.len(), |found| from + found + pattern.len())
}

/// The offset of the tag that closes the raw text element `name`, or the end.
fn raw_text_end(html: &str, from: usize, name: &str) -> usize {
    let mut at = from;
    while let Some(found) = html[at..].find("</") {
        let start = at + found;
        if tag_name(&html[start + 2..])
            .is_some_and(|found| found.eq_ignore_ascii_case(name))
        {
            return start;
        }
        at = start + 2;
    }
    html.len()
}

/// The element name `text` starts with.
fn tag_name(text: &str) -> Option<&str> {
    if !text.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let end = text
        .find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
        .unwrap_or(text.len());
    Some(&text[..end])
}

/// Reads the opening tag at `start` and returns it with the offset after it.
fn open_tag(html: &str, start: usize) -> Option<(OpenTag, usize)> {
    let name = tag_name(&html[start + 1..])?;
    let mut tag = OpenTag {
        name: name.to_ascii_lowercase(),
        attributes: Vec::new(),
    };
    let mut at = start + 1 + name.len();
    loop {
        at += span_of(&html[at..], |c| c.is_ascii_whitespace() || c == '/');
        let rest = &html[at..];
        if rest.starts_with('>') {
            return Some((tag, at + 1));
        }
        if rest.is_empty() {
            return None;
        }
        // A stray `=` starts a name, so that every step moves on.
        let first = rest.chars().next().map_or(0, char::len_utf8);
        let length = first
            + span_of(&rest[first..], |c| {
                !c.is_ascii_whitespace() && !matches!(c, '/' | '>' | '=')
            });
        let attribute = rest[..length].to_ascii_lowercase();
        at += length;
        let equals = at + span_of(&html[at..], |c| c.is_ascii_whitespace());
        let mut value = "";
        if html[equals..].starts_with('=') {
            at = equals + 1;
            at += span_of(&html[at..], |c| c.is_ascii_whitespace());
            let rest = &html[at..];
            match rest.chars().next() {
                Some(quote @ ('"' | '\'')) => {
                    let end = rest[1..].find(quote)?;
                    value = &rest[1..1 + end];
                    at += end + 2;
                }
                _ => {
                    let end =
                        span_of(rest, |c| !c.is_ascii_whitespace() && c != '>');
                    value = &rest[..end];
                    at += end;
                }
            }
        }
        // As in browsers, the first of two attributes with one name counts.
        if tag.attribute(&attribute).is_none() {
            tag.attributes.push((attribute, decode(value)));
        }
    }
}

/// Length of the start of `text` whose characters all match.
fn span_of(text: &str, matches: impl Fn(char) -> bool) -> usize {
    text.find(|c: char| !matches(c)).unwrap_or(text.len())
}

/// Replaces the character references (`&amp;`, `&#8594;`) in `text`.
pub(crate) fn decode(text: &str) -> String {
    // The longest named reference has 31 characters between `&` and `;`.
    const LONGEST: usize = 33;
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest
            .bytes()
            .take(LONGEST)
            .position(|byte| byte == b';')
            .map(|end| end + 1);
        match end.and_then(|end| Some((reference(&rest[..end])?, end))) {
            Some((character, end)) => {
                out.push_str(&character);
                rest = &rest[end..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// What one character reference stands for. pulldown-cmark has the table of
/// names and only offers it through parsing.
fn reference(reference: &str) -> Option<String> {
    let body = &reference[1..reference.len() - 1];
    let body = body.strip_prefix('#').unwrap_or(body);
    if body.is_empty() || !body.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return None;
    }
    let decoded: String = Parser::new(reference)
        .filter_map(|event| match event {
            Event::Text(text) => Some(text.into_string()),
            _ => None,
        })
        .collect();
    (decoded != reference && !decoded.is_empty()).then_some(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(html: &str) -> Vec<String> {
        tokenize(html)
            .into_iter()
            .map(|(token, range)| match token {
                Token::Open(tag) => format!("<{}> {:?}", tag.name, tag.attributes),
                Token::Close(name) => format!("</{name}>"),
                Token::Text => html[range].to_string(),
            })
            .collect()
    }

    #[test]
    fn tags_text_and_attributes() {
        assert_eq!(
            tokens(
                "a<IMG src=\"x>y.png\"\n  Width=20 alt='1 &lt; 2' hidden/>b</IMG >c"
            ),
            [
                "a",
                r#"<img> [("src", "x>y.png"), ("width", "20"), ("alt", "1 < 2"), ("hidden", "")]"#,
                "b",
                "</img>",
                "c"
            ]
        );
    }

    #[test]
    fn what_is_not_a_tag_is_text() {
        assert_eq!(tokens("1 < 2 <- 3 <"), ["1 < 2 <- 3 <"]);
        assert_eq!(tokens("a <img src=\"x"), ["a <img src=\"x"]);
        assert_eq!(
            tokens("a<!-- <b> -->b<!DOCTYPE html>c<?x?>d"),
            ["a", "b", "c", "d"]
        );
        assert_eq!(tokens("a<!-- never closed"), ["a"]);
        assert_eq!(
            tokens("<script>if (a<b) x()</script>c"),
            ["<script> []", "if (a<b) x()", "</script>", "c"]
        );
    }

    #[test]
    fn lengths_are_read_as_in_browsers() {
        let length = |html: &str| match tokenize(html).remove(0).0 {
            Token::Open(tag) => tag.length("width"),
            other => panic!("{other:?}"),
        };
        assert_eq!(length("<img width=200/>"), Some(Length::Pixels(200.0)));
        assert_eq!(length("<img width=' 20.5px'>"), Some(Length::Pixels(20.5)));
        assert_eq!(length("<img width=50%>"), Some(Length::Percent(50.0)));
        for none in ["auto", "0", "-5", "''", "1.2.3"] {
            assert_eq!(length(&format!("<img width={none}>")), None, "{none}");
        }
    }

    #[test]
    fn character_references_are_decoded() {
        assert_eq!(
            decode("a &amp; b &lt;c&gt; &#8594; &#x41;"),
            "a & b <c> → A"
        );
        assert_eq!(decode("&copy;&nbsp;2026"), "©\u{a0}2026");
        assert_eq!(decode("a & b; &nonsense; &;"), "a & b; &nonsense; &;");
    }
}
