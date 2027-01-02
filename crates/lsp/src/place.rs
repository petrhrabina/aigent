//! A place in a text as the language servers count it.

use std::ops::Range;

use encoding::utf16_at;
use floem_rope::Rope;
use lsp_types::Position;

/// A place in a text as language servers count it: from zero, and in units of UTF-16.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Utf16Position {
    /// From zero.
    pub line: u32,
    /// From zero, two for a letter outside of the basic plane.
    pub column: u32,
}

/// Where a place of a server is in its first line, in bytes.
#[must_use]
pub fn in_line(line: &str, place: &Range<Utf16Position>) -> Range<usize> {
    let start = byte_at(line, place.start.column);
    let end = if place.end.line == place.start.line {
        byte_at(line, place.end.column)
    } else {
        line.len()
    };
    start..end.max(start)
}

/// The start of the character at the column, a place in the middle of one is that character. After the
/// end of the line is its end.
fn byte_at(line: &str, column: u32) -> usize {
    let mut left = column as usize;
    for (at, letter) in line.char_indices() {
        if left < letter.len_utf16() {
            return at;
        }
        left -= letter.len_utf16();
    }
    line.len()
}

/// The place of a byte of the text in the words of the protocol. The byte is a boundary of a character.
pub(crate) fn position_of(text: &Rope, byte: usize) -> Position {
    let line = text.line_of_offset(byte);
    let before = text.iter_chunks(text.offset_of_line(line)..byte);
    let column = before.map(|chunk| utf16_at(chunk, chunk.len())).sum();
    // The protocol counts in 32 bits.
    let count = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
    Position::new(count(line), count(column))
}

#[cfg(test)]
mod tests {
    use floem_rope::Rope;
    use lsp_types::Position;

    use super::{Utf16Position, in_line, position_of};

    #[test]
    fn a_byte_has_its_line_and_its_units_of_utf_16() {
        let text = Rope::from("é😀b\r\n\nč😀");
        for (byte, line, character) in [
            (0, 0, 0),
            (2, 0, 1),
            (6, 0, 3),
            (7, 0, 4),
            (9, 1, 0),
            (10, 2, 0),
            (12, 2, 1),
            (16, 2, 3),
        ] {
            let place = Position::new(line, character);
            assert_eq!(position_of(&text, byte), place, "byte {byte}");
        }
        // A long line is in more pieces of the rope.
        let long = Rope::from(format!("a\n{}", "é😀".repeat(5_000)));
        assert_eq!(position_of(&long, long.len()), Position::new(1, 15_000));
    }

    #[test]
    fn a_place_is_in_bytes_of_its_first_line() {
        let at = |line, column| Utf16Position { line, column };
        // Two units of UTF-16 and four bytes.
        let line = "a😀č b";
        assert_eq!(in_line(line, &(at(4, 1)..at(4, 3))), 1..5);
        assert_eq!(in_line(line, &(at(4, 3)..at(4, 4))), 5..7);
        assert_eq!(in_line(line, &(at(4, 5)..at(6, 0))), 8..line.len());
        assert_eq!(in_line(line, &(at(4, 90)..at(4, 95))), 9..9);
        assert_eq!(
            in_line(line, &(at(4, 2)..at(4, 2))),
            1..1,
            "inside of a letter"
        );
        assert_eq!(in_line(line, &(at(4, 4)..at(4, 1))), 7..7, "turned around");
    }
}
