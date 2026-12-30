//! A place in a text as the language servers count it.

use std::ops::Range;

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

#[cfg(test)]
mod tests {
    use super::{Utf16Position, in_line};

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
