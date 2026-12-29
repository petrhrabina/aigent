//! What has changed between two texts, and where a place of the one is in the other. No window.

use std::ops::Range;

use domain::Utf16Position;
use encoding::offset_utf16_to_utf8;
use gpui_kit::component::{Rope, RopeExt};

/// A part of a text that another one has taken the place of, in bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub start: usize,
    /// The end of the part in the text before.
    pub old_end: usize,
    /// The end of what is there in the text after.
    pub new_end: usize,
}

impl Span {
    /// What makes `after` of `before`, as small as it can be. `None` when they are the same.
    ///
    /// `claimed` is where the editor says the change was. It decides between places that are equally
    /// good: of `aa` typed before another `a` only the editor knows which is new. A claim that does
    /// not explain the whole change is not believed.
    pub(crate) fn between(
        before: &Rope,
        after: &Rope,
        claimed: Option<Span>,
    ) -> Option<Self> {
        let limit = before.len().min(after.len());
        let same_start = common_start(before, after);
        if same_start == before.len() && same_start == after.len() {
            return None;
        }
        let same_end = common_end(before, after).min(limit);

        let explains = |claim: &Span| {
            claim.start <= claim.old_end.min(claim.new_end)
                && claim.old_end <= before.len()
                && claim.new_end <= after.len()
                && before.len() - claim.old_end == after.len() - claim.new_end
                && same_start >= claim.start
                && same_end >= before.len() - claim.old_end
        };
        let whole = Span {
            start: 0,
            old_end: before.len(),
            new_end: after.len(),
        };
        let within = claimed.filter(explains).unwrap_or(whole);

        // Inside of the claim the start goes first, the end takes what is left.
        let shorter = within.old_end.min(within.new_end);
        let start = before.floor_char_boundary(same_start.min(shorter));
        let end = same_end.min(before.len() - start).min(after.len() - start);
        let old_end = before.ceil_char_boundary(before.len() - end);
        let end = before.len() - old_end;
        Some(Span {
            start,
            old_end,
            new_end: after.len() - end,
        })
    }

    /// Makes one change of this one and of `next`, which came right after it, if `next` changes
    /// nothing but what this one has written. A word that is typed is one change this way, and one
    /// that is typed and deleted is none.
    pub(crate) fn absorbs(&mut self, next: &Span) -> bool {
        let is_within = next.start >= self.start && next.old_end <= self.new_end;
        if is_within {
            self.new_end = self.new_end - next.old_end + next.new_end;
        }
        is_within
    }

    /// Where a range of the text before is in the text after. What is written right before it or
    /// right after it does not belong to it. `None` when all of it is gone or replaced, an empty
    /// range has nothing to lose and stays.
    pub fn moves(&self, range: &Range<usize>) -> Option<Range<usize>> {
        let removes = self.start < self.old_end;
        let covers = self.start <= range.start && range.end <= self.old_end;
        if !range.is_empty() && removes && covers {
            return None;
        }
        let after = |offset: usize| offset - self.old_end + self.new_end;
        let end = match range.end {
            end if end <= self.start => end,
            end if end >= self.old_end => after(end),
            _ => self.start,
        };
        let start = match range.start {
            _ if range.is_empty() => end,
            start if start >= self.old_end => after(start),
            start if start <= self.start => start,
            _ => self.new_end,
        };
        Some(start..end)
    }
}

/// How many bytes at the start of both texts are the same.
fn common_start(a: &Rope, b: &Rope) -> usize {
    let (mut a, mut b) = (a.chunks(), b.chunks());
    let (mut of_a, mut of_b): (&[u8], &[u8]) = (&[], &[]);
    let mut same = 0;
    loop {
        if of_a.is_empty() {
            of_a = a.next().unwrap_or_default().as_bytes();
        }
        if of_b.is_empty() {
            of_b = b.next().unwrap_or_default().as_bytes();
        }
        let len = of_a.len().min(of_b.len());
        if len == 0 {
            return same;
        }
        let (left, right) = (&of_a[..len], &of_b[..len]);
        // Two versions of one text share most of their chunks.
        if !std::ptr::eq(left, right) && left != right {
            let differ = left.iter().zip(right).take_while(|(a, b)| a == b);
            return same + differ.count();
        }
        same += len;
        (of_a, of_b) = (&of_a[len..], &of_b[len..]);
    }
}

/// How many bytes at the end of both texts are the same.
fn common_end(a: &Rope, b: &Rope) -> usize {
    let mut a = a.chunks_at(a.len()).0.reversed();
    let mut b = b.chunks_at(b.len()).0.reversed();
    let (mut of_a, mut of_b): (&[u8], &[u8]) = (&[], &[]);
    let mut same = 0;
    loop {
        if of_a.is_empty() {
            of_a = a.next().unwrap_or_default().as_bytes();
        }
        if of_b.is_empty() {
            of_b = b.next().unwrap_or_default().as_bytes();
        }
        let len = of_a.len().min(of_b.len());
        if len == 0 {
            return same;
        }
        let (rest_a, left) = of_a.split_at(of_a.len() - len);
        let (rest_b, right) = of_b.split_at(of_b.len() - len);
        if !std::ptr::eq(left, right) && left != right {
            let pairs = left.iter().rev().zip(right.iter().rev());
            return same + pairs.take_while(|(a, b)| a == b).count();
        }
        same += len;
        (of_a, of_b) = (rest_a, rest_b);
    }
}

/// The byte at a position of a language server. One past the end of its line is that end, before
/// the line break, and one past the last line is the end of the text.
pub(crate) fn offset_at(text: &Rope, position: Utf16Position) -> usize {
    let line = position.line as usize;
    if line >= text.lines_len() {
        return text.len();
    }
    let line = text.line_start_offset(line)..text.line_end_offset(line);
    let mut chars = text.slice(line.clone());
    if chars.len() > 0 && chars.byte(chars.len() - 1) == b'\r' {
        chars = chars.slice(..chars.len() - 1);
    }
    line.start + offset_utf16_to_utf8(chars.char_indices(), position.column as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn between(
        before: &str,
        after: &str,
        claimed: Option<[usize; 3]>,
    ) -> [usize; 3] {
        let claimed = claimed.map(|[start, old_end, new_end]| Span {
            start,
            old_end,
            new_end,
        });
        let (before, after) = (Rope::from(before), Rope::from(after));
        let span = Span::between(&before, &after, claimed).unwrap();
        [span.start, span.old_end, span.new_end]
    }

    #[test]
    fn a_change_is_as_small_as_it_can_be() {
        for (before, after, span) in [
            ("one two", "one, two", [3, 3, 4]),
            ("one, two", "one two", [3, 4, 3]),
            ("a", "", [0, 1, 0]),
            ("", "a", [0, 0, 1]),
            // The first bytes of both letters are the same, so are the last of the other two.
            ("xéy", "xèy", [1, 3, 3]),
            ("xéy", "xĩy", [1, 3, 3]),
            ("a😀b", "a😁b", [1, 5, 5]),
        ] {
            assert_eq!(between(before, after, None), span, "{before:?} {after:?}");
            // A dead key on the keyboard reports the whole text as replaced.
            let all = [0, before.len(), after.len()];
            assert_eq!(between(before, after, Some(all)), span);
        }
        let same = Rope::from("same");
        assert_eq!(Span::between(&same, &same, None), None);
    }

    #[test]
    fn the_editor_says_which_of_equal_letters_is_new() {
        assert_eq!(between("aab", "aaab", None), [2, 2, 3]);
        assert_eq!(between("aab", "aaab", Some([0, 0, 1])), [0, 0, 1]);
        assert_eq!(between("aaab", "aab", Some([1, 2, 1])), [1, 2, 1]);
        // It is not believed when the change was elsewhere, or when the numbers make no sense.
        for wrong in [[3, 3, 4], [0, 1, 3], [9, 9, 10], [2, 1, 2]] {
            assert_eq!(between("aab", "xaab", Some(wrong)), [0, 0, 1]);
        }
    }

    #[test]
    fn a_range_moves_with_its_text() {
        let moves = |[start, old_end, new_end]: [usize; 3], range| {
            Span {
                start,
                old_end,
                new_end,
            }
            .moves(&range)
        };
        for (edit, range, moved) in [
            // Before it, after it and right beside it.
            ([0, 0, 2], 4..7, Some(6..9)),
            ([1, 3, 1], 4..7, Some(2..5)),
            ([8, 8, 9], 4..7, Some(4..7)),
            ([4, 4, 5], 4..7, Some(5..8)),
            ([7, 7, 8], 4..7, Some(4..7)),
            // Inside of it, and over one of its ends.
            ([5, 5, 7], 4..7, Some(4..9)),
            ([5, 6, 5], 4..7, Some(4..6)),
            ([4, 5, 6], 4..7, Some(4..8)),
            ([2, 5, 3], 4..7, Some(3..5)),
            ([6, 9, 7], 4..7, Some(4..6)),
            // All of it.
            ([4, 7, 4], 4..7, None),
            ([4, 7, 5], 4..7, None),
            ([0, 9, 1], 4..7, None),
            // A place without a length.
            ([4, 4, 6], 4..4, Some(4..4)),
            ([1, 1, 2], 4..4, Some(5..5)),
            ([2, 6, 3], 4..4, Some(2..2)),
        ] {
            assert_eq!(moves(edit, range.clone()), moved, "{edit:?} {range:?}");
        }
    }

    #[test]
    fn what_is_typed_and_deleted_is_no_change() {
        let span = |start, old_end, new_end| Span {
            start,
            old_end,
            new_end,
        };
        let mut word = span(4, 4, 5);
        assert!(word.absorbs(&span(5, 5, 6)));
        assert_eq!(word, span(4, 4, 6));
        assert!(!word.absorbs(&span(3, 3, 4)), "in front of it");
        assert!(!word.absorbs(&span(5, 7, 5)), "past its end");
        assert!(word.absorbs(&span(4, 6, 4)));
        assert_eq!(word.moves(&(4..9)), Some(4..9));
        assert_eq!(word.moves(&(2..4)), Some(2..4));
    }

    #[test]
    fn a_position_of_a_server_counts_units_of_utf_16() {
        let text = Rope::from("a😀é\r\nb\n");
        let at = |line, column| offset_at(&text, Utf16Position { line, column });
        // The smile has two units and four bytes, a place inside of it does not cut it.
        assert_eq!([at(0, 0), at(0, 1), at(0, 3), at(0, 4)], [0, 1, 5, 7]);
        assert!(text.is_char_boundary(at(0, 2)));
        // Past the end of the line is before its break.
        assert_eq!([at(0, 5), at(0, 99), at(1, 0), at(1, 9)], [7, 7, 9, 10]);
        assert_eq!([at(2, 0), at(2, 5), at(9, 0)], [11, 11, 11]);
        assert_eq!(
            offset_at(&Rope::new(), Utf16Position { line: 0, column: 3 }),
            0
        );
    }
}

/// What holds for all texts.
#[cfg(test)]
mod properties {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn a_change_between_two_texts_makes_the_one_of_the_other(
            before in "[ab\n\ré😀]{0,40}",
            after in "[ab\n\ré😀]{0,40}",
            claim in proptest::option::of((0..90usize, 0..90usize, 0..90usize)),
        ) {
            let claimed = claim.map(|(start, old_end, new_end)| Span {
                start,
                old_end,
                new_end,
            });
            let (old, new) = (Rope::from(&*before), Rope::from(&*after));
            match Span::between(&old, &new, claimed) {
                None => prop_assert_eq!(before, after),
                Some(span) => {
                    let mut made = before.clone();
                    let new_part = &after[span.start..span.new_end];
                    made.replace_range(span.start..span.old_end, new_part);
                    prop_assert_eq!(&made, &after);
                    prop_assert!(!new_part.is_empty() || span.start < span.old_end);
                }
            }
        }
    }
}
