//! One change of an open document as the language servers are told of it.

use std::sync::OnceLock;

use encoding::rope_text_pos::RopeTextPosition;
use floem_editor_core::buffer::rope_text::RopeTextRef;
use floem_rope::{Rope, RopeDelta};
use lsp_types::{
    Range, TextDocumentContentChangeEvent, VersionedTextDocumentIdentifier,
};

/// It goes to every server of the document. What a kind of server is sent is made only once, by the
/// first one that needs it.
pub struct DocumentChange {
    pub(crate) language_id: String,
    pub(crate) document: VersionedTextDocumentIdentifier,
    /// The edits, each in the text after the one before it.
    deltas: Vec<RopeDelta>,
    before: Rope,
    pub(crate) after: Rope,
    whole: OnceLock<Vec<TextDocumentContentChangeEvent>>,
    parts: OnceLock<Vec<TextDocumentContentChangeEvent>>,
}

impl DocumentChange {
    pub(crate) fn new(
        language_id: String,
        document: VersionedTextDocumentIdentifier,
        deltas: Vec<RopeDelta>,
        before: Rope,
        after: Rope,
    ) -> Self {
        Self {
            language_id,
            document,
            deltas,
            before,
            after,
            whole: OnceLock::new(),
            parts: OnceLock::new(),
        }
    }

    /// The text after the change.
    pub(crate) fn whole(&self) -> Vec<TextDocumentContentChangeEvent> {
        let whole = || {
            vec![TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: self.after.to_string(),
            }]
        };
        self.whole.get_or_init(whole).clone()
    }

    /// Only what has changed, if a server is sure to mean the same places by it.
    pub(crate) fn parts(&self) -> Vec<TextDocumentContentChangeEvent> {
        self.parts
            .get_or_init(|| {
                parts_of(&self.deltas, &self.before).unwrap_or_else(|| self.whole())
            })
            .clone()
    }
}

/// `None` when the whole text has to be sent.
fn parts_of(
    deltas: &[RopeDelta],
    before: &Rope,
) -> Option<Vec<TextDocumentContentChangeEvent>> {
    let mut text = before.clone();
    let mut parts = Vec::with_capacity(deltas.len());
    for delta in deltas {
        let (interval, new_len) = delta.summary();
        let (start, end) = interval.start_end();
        // A text that is replaced whole must not depend on what the server had.
        if (start, end) == (0, text.len()) && !text.is_empty()
            || is_in_line_break(&text, start)
            || is_in_line_break(&text, end)
            || has_lone_return(&text)
        {
            return None;
        }
        let places = RopeTextRef::new(&text);
        let range = Range {
            start: places.offset_to_position(start),
            end: places.offset_to_position(end),
        };
        text = delta.apply(&text);
        parts.push(TextDocumentContentChangeEvent {
            range: Some(range),
            range_length: None,
            text: text.slice_to_cow(start..start + new_len).into_owned(),
        });
    }
    Some(parts)
}

/// Whether the offset is between the two characters of a CRLF. A position cannot name that place.
fn is_in_line_break(text: &Rope, offset: usize) -> bool {
    offset > 0
        && offset < text.len()
        && text.byte_at(offset - 1) == b'\r'
        && text.byte_at(offset) == b'\n'
}

/// Whether a `\r` is there without a `\n`. By the protocol it ends a line, for the rope and for many
/// servers it does not, so the numbers of the lines after it are not sure.
fn has_lone_return(text: &Rope) -> bool {
    let mut ends_with_return = false;
    for chunk in text.iter_chunks(..) {
        if ends_with_return && !chunk.starts_with('\n') {
            return true;
        }
        ends_with_return = chunk.ends_with('\r');
        let mut returns = chunk.match_indices('\r').map(|(at, _)| at + 1);
        if returns.any(|next| next < chunk.len() && chunk.as_bytes()[next] != b'\n')
        {
            return true;
        }
    }
    ends_with_return
}

#[cfg(test)]
mod tests {
    use lsp_types::Position;

    use super::*;

    fn edit(range: std::ops::Range<usize>, text: &str, len: usize) -> RopeDelta {
        RopeDelta::simple_edit(range, Rope::from(text), len)
    }

    /// The range of the change and its text, or the text alone when it is the whole one.
    fn told(before: &str, deltas: &[RopeDelta]) -> Vec<(Option<Range>, String)> {
        let before = Rope::from(before);
        let after = deltas
            .iter()
            .fold(before.clone(), |text, delta| delta.apply(&text));
        let uri = lsp_types::Url::parse("file:///a.txt").unwrap();
        let document = VersionedTextDocumentIdentifier::new(uri, 2);
        let deltas = deltas.to_vec();
        DocumentChange::new(String::new(), document, deltas, before, after)
            .parts()
            .into_iter()
            .map(|part| (part.range, part.text))
            .collect()
    }

    fn at(start: (u32, u32), end: (u32, u32)) -> Option<Range> {
        let position = |(line, character)| Position::new(line, character);
        Some(Range::new(position(start), position(end)))
    }

    #[test]
    fn a_server_is_told_only_what_has_changed() {
        // Before the smile there are 5 bytes and 3 units of UTF-16, the smile has 4 and 2.
        let text = "é\r\na😀b";
        let len = text.len();
        assert_eq!(
            told(text, &[edit(5..9, "xy", len)]),
            [(at((1, 1), (1, 3)), "xy".to_string())]
        );
        // The second edit speaks of the text after the first.
        assert_eq!(
            told("ab", &[edit(1..1, "\n", 2), edit(2..3, "", 3)]),
            [
                (at((0, 1), (0, 1)), "\n".to_string()),
                (at((1, 0), (1, 1)), String::new()),
            ]
        );
        assert_eq!(
            told("", &[edit(0..0, "a", 0)]),
            [(at((0, 0), (0, 0)), "a".to_string())]
        );
    }

    #[test]
    fn a_place_that_a_server_could_mistake_brings_the_whole_text() {
        for (what, before, delta, after) in [
            ("a cut line break", "a\r\nb", edit(2..3, "", 4), "a\rb"),
            ("a lone return", "a\rb\nc", edit(4..5, "x", 5), "a\rb\nx"),
            ("one at the end", "a\r", edit(0..0, "x", 2), "xa\r"),
            ("all of it", "a\nb", edit(0..3, "c", 3), "c"),
        ] {
            let whole = [(None, after.to_string())];
            assert_eq!(told(before, &[delta]), whole, "{what}");
        }
    }
}
