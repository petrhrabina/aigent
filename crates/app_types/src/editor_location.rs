use std::path::PathBuf;

use floem::peniko::kurbo::Vec2;
use floem_rope::Rope;
use language::{buffer::rope_text::RopeText, rope_text_pos::RopeTextPosition};
use lsp_types::Position;

#[derive(Clone, Debug, PartialEq)]
pub struct EditorLocation {
    pub path: PathBuf,
    pub position: Option<EditorPosition>,
    pub scroll_offset: Option<Vec2>,
    // This will ignore unconfirmed editors, and always create new editors
    // if there's no match path on the active editor tab
    pub ignore_unconfirmed: bool,
    // This will stop finding matching path on different editor tabs
    pub same_editor_tab: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorPosition {
    Line(usize),
    Position(Position),
    Offset(usize),
}

impl EditorPosition {
    pub fn to_offset(&self, text: &impl RopeText) -> usize {
        match self {
            EditorPosition::Line(n) => text.first_non_blank_character_on_line(*n),
            EditorPosition::Position(position) => text.offset_of_position(position),
            // The text can have changed since the offset was saved.
            EditorPosition::Offset(offset) => offset_within(text.text(), *offset),
        }
    }
}

/// `offset`, or the end of `text` past it, at the start of a character. A `\r\n` counts as one.
pub fn offset_within(text: &Rope, offset: usize) -> usize {
    let offset = text
        .at_or_prev_codepoint_boundary(offset.min(text.len()))
        .unwrap_or(0);
    let is_in_break = offset > 0
        && offset < text.len()
        && text.byte_at(offset - 1) == b'\r'
        && text.byte_at(offset) == b'\n';
    offset - usize::from(is_in_break)
}

#[cfg(test)]
mod tests {
    use floem_rope::Rope;
    use language::buffer::rope_text::RopeTextVal;

    use super::EditorPosition;

    #[test]
    fn a_saved_offset_is_held_within_a_text_that_changed_since() {
        let text = RopeTextVal::new(Rope::from("a\u{e9}b"));
        let offsets = [1, 2, 3, 4, 9]
            .map(|offset| EditorPosition::Offset(offset).to_offset(&text));
        assert_eq!(offsets, [1, 1, 3, 4, 4]);
    }
}
