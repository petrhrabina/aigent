//! Places in a text, counted in bytes and in units of UTF-16, as the protocol of language servers counts
//! them. The text is mostly one line.
//!
//! Each place is brought to a boundary of a character: one inside of a character is the end of that
//! character, one past the end of the text is its end.

#![deny(missing_docs)]

/// How many units of UTF-16 are before the byte.
#[must_use]
pub fn utf16_at(text: &str, byte: usize) -> usize {
    let before = &text[..text.ceil_char_boundary(byte)];
    before.chars().map(char::len_utf16).sum()
}

/// The byte that has so many units of UTF-16 before it. The text after it is not read.
#[must_use]
pub fn byte_at(text: &str, utf16: usize) -> usize {
    let mut left = utf16;
    for (at, character) in text.char_indices() {
        if left == 0 {
            return at;
        }
        left = left.saturating_sub(character.len_utf16());
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn a_smile_has_two_units_and_four_bytes() {
        let text = "é😀b";
        for (byte, utf16) in [(0, 0), (2, 1), (6, 3), (7, 4)] {
            assert_eq!(utf16_at(text, byte), utf16, "byte {byte}");
            assert_eq!(byte_at(text, utf16), byte, "unit {utf16}");
        }
        // Inside of a letter and past the end.
        assert_eq!(
            [1, 3, 5, 8, 99].map(|at| utf16_at(text, at)),
            [1, 3, 3, 4, 4]
        );
        assert_eq!([2, 5, 99].map(|at| byte_at(text, at)), [6, 7, 7]);
        assert_eq!((utf16_at("", 1), byte_at("", 1)), (0, 0));
    }

    /// The boundaries of the characters, in bytes and in units as std counts them.
    fn boundaries(text: &str) -> Vec<(usize, usize)> {
        let starts = text.char_indices().map(|(at, _)| at);
        let bytes = starts.chain([text.len()]);
        bytes
            .map(|at| (at, text[..at].encode_utf16().count()))
            .collect()
    }

    /// Letters of one to four bytes, or any characters.
    fn text() -> impl Strategy<Value = String> {
        prop_oneof!["[a\né€😀\u{301}]{0,20}", any::<String>()]
    }

    proptest! {
        #[test]
        fn a_boundary_goes_there_and_back(text in text()) {
            for (byte, utf16) in boundaries(&text) {
                prop_assert_eq!(utf16_at(&text, byte), utf16);
                prop_assert_eq!(byte_at(&text, utf16), byte);
            }
        }

        /// So a result is always a boundary, and a later place never has an earlier one.
        #[test]
        fn another_place_goes_to_the_next_boundary(text in text()) {
            let boundaries = boundaries(&text);
            let last = boundaries[boundaries.len() - 1];
            for at in 0..text.len() + 3 {
                let next = boundaries.iter().find(|(byte, _)| *byte >= at);
                prop_assert_eq!(utf16_at(&text, at), next.unwrap_or(&last).1);
                let next = boundaries.iter().find(|(_, utf16)| *utf16 >= at);
                prop_assert_eq!(byte_at(&text, at), next.unwrap_or(&last).0);
            }
        }
    }
}
