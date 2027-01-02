//! What has changed between two texts, and where a place of the one is in the other. No window.

use std::ops::Range;
use std::time::{Duration, Instant};

use encoding::byte_at;
use gpui_kit::component::{Rope, RopeExt};
use lsp::Utf16Position;
use similar::{Algorithm, DiffTag, capture_diff_slices_deadline};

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

pub(crate) fn is_same(a: &Rope, b: &Rope) -> bool {
    // Mostly the lengths say it, and a rope shares its pieces with the one it was made from.
    a.len() == b.len() && common_start(a, b) == a.len()
}

/// The edits that make `after` of `before`, each in `before`, in order and apart. By lines, so that
/// a caret between two changed places stays where it is. A diff that would take too long is coarser.
pub(crate) fn changes(before: &str, after: &str) -> Vec<(Range<usize>, String)> {
    let (old, new) = (lines(before), lines(after));
    let deadline = Instant::now() + LONGEST_DIFF;
    let diff =
        capture_diff_slices_deadline(Algorithm::Myers, &old, &new, Some(deadline));
    let (old, new) = (starts(&old), starts(&new));
    // The places are counted here. The library moves an insertion among equal lines and leaves its
    // old place as it was.
    let (mut old_line, mut new_line) = (0, 0);
    let edits = diff.into_iter().filter_map(|it| {
        let from = old[old_line]..old[old_line + it.old_range().len()];
        let to = new[new_line]..new[new_line + it.new_range().len()];
        old_line += it.old_range().len();
        new_line += it.new_range().len();
        if it.tag() == DiffTag::Equal {
            return None;
        }
        let (removed, written) = (&before[from.clone()], &after[to]);
        // Within a line only what differs.
        let same = |pairs: &mut dyn Iterator<Item = (char, char)>| -> usize {
            let same = pairs.take_while(|(a, b)| a == b);
            same.map(|(a, _)| a.len_utf8()).sum()
        };
        let start = same(&mut removed.chars().zip(written.chars()));
        let (removed, written) = (&removed[start..], &written[start..]);
        let end = same(&mut removed.chars().rev().zip(written.chars().rev()));
        let text = written[..written.len() - end].to_string();
        Some((from.start + start..from.end - end, text))
    });
    edits.collect()
}

/// How long a diff may look for the smallest change.
const LONGEST_DIFF: Duration = Duration::from_millis(500);

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// The byte where each line starts, and the end.
fn starts(lines: &[&str]) -> Vec<usize> {
    let ends = lines.iter().scan(0, |end, line| {
        *end += line.len();
        Some(*end)
    });
    std::iter::once(0).chain(ends).collect()
}

/// How the lines of a file end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnding {
    /// `\n`, and a file without any line break too.
    Lf,
    /// `\r\n`.
    Crlf,
    /// Some with the one and some with the other.
    Mixed,
}

impl LineEnding {
    pub(crate) fn of(text: &Rope) -> Self {
        let (mut before, mut lf, mut crlf) = (0, false, false);
        for byte in text.chunks().flat_map(str::bytes) {
            if byte == b'\n' {
                match before {
                    b'\r' => crlf = true,
                    _ => lf = true,
                }
                if lf && crlf {
                    return Self::Mixed;
                }
            }
            before = byte;
        }
        if crlf { Self::Crlf } else { Self::Lf }
    }

    /// The edits after which all lines end so. A file with both is left as it is.
    pub(crate) fn put_right(self, text: &Rope) -> Vec<(Range<usize>, String)> {
        match self {
            Self::Crlf => to_crlf(text),
            Self::Lf => to_lf(text),
            Self::Mixed => Vec::new(),
        }
    }
}

/// The edits that put a `\r` before each `\n` without one.
fn to_crlf(text: &Rope) -> Vec<(Range<usize>, String)> {
    let mut before = 0;
    let bytes = text.chunks().flat_map(str::bytes).enumerate();
    let alone = bytes.filter_map(|(at, byte)| {
        let is_alone = byte == b'\n' && before != b'\r';
        before = byte;
        is_alone.then(|| (at..at, "\r".to_string()))
    });
    alone.collect()
}

/// The edits that take the `\r` before each `\n` away.
fn to_lf(text: &Rope) -> Vec<(Range<usize>, String)> {
    let mut before = 0;
    let bytes = text.chunks().flat_map(str::bytes).enumerate();
    let pairs = bytes.filter_map(|(at, byte)| {
        let is_pair = byte == b'\n' && before == b'\r';
        before = byte;
        is_pair.then(|| (at - 1..at, String::new()))
    });
    pairs.collect()
}

/// Where the ranges of the text before the edits are after them. One whose text is gone is empty.
pub(crate) fn follow(
    ranges: impl IntoIterator<Item = Range<usize>>,
    edits: &[(Range<usize>, String)],
) -> Vec<Range<usize>> {
    let moved = ranges.into_iter().map(|range| {
        // From the last one, so that the places of the others still hold.
        edits.iter().rev().fold(range, |range, (old, new)| {
            let span = Span {
                start: old.start,
                old_end: old.end,
                new_end: old.start + new.len(),
            };
            span.moves(&range).unwrap_or(old.start..old.start)
        })
    });
    moved.collect()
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
    let start = text.line_start_offset(line);
    let end = text.line_end_offset(line);
    let line = text.slice(start..end).to_string();
    // The last line has no break, so a return at its end is a part of it.
    let line = if end < text.len() {
        line.strip_suffix('\r').unwrap_or(&line)
    } else {
        &line
    };
    start + byte_at(line, position.column as usize)
}

#[cfg(test)]
// A list of one range is what is meant.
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
            ("xab", "ab", [0, 1, 0]),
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

    /// A rope has a long text in pieces, which are others after an edit at its start.
    #[test]
    fn a_change_in_a_long_text_is_as_small() {
        let text = "one line\n".repeat(2_000);
        let longer = format!("x{text}");
        assert_eq!(between(&text, &longer, None), [0, 0, 1]);
        assert_eq!(between(&longer, &text, None), [0, 1, 0]);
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
    fn a_new_text_changes_only_the_lines_that_differ() {
        let before = "use a;\nfn one() {}\nfn two() {}\nlast\nend\n";
        let after = "use a;\nuse b;\nfn one() {}\nfn too() {}\nlast\n";
        let edits = changes(before, after);
        let edit = |range: Range<usize>, text: &str| (range, text.to_string());
        assert_eq!(
            edits,
            [edit(7..7, "use b;\n"), edit(23..24, "o"), edit(36..40, "")]
        );
        // A caret at `one`, a selection over the name `two` and a caret in what is gone.
        let kept = follow([10..10, 22..27, 38..38], &edits);
        assert_eq!(kept, [17..17, 29..34, 43..43]);
        assert_eq!(changes(before, before), []);

        // The library names a wrong place for a line that comes among equal ones.
        let mut made = "a\n\n\n".to_string();
        for (range, text) in changes(&made, "\né\n\n\n").iter().rev() {
            made.replace_range(range.clone(), text);
        }
        assert_eq!(made, "\né\n\n\n");
    }

    #[test]
    fn line_breaks_are_put_right_in_a_file_that_has_one_kind() {
        use LineEnding::{Crlf, Lf, Mixed};
        for (text, is) in [
            ("a\r\nb\r\n", Crlf),
            ("a\r\nb\n", Mixed),
            ("a\nb\r\n", Mixed),
            ("a\n", Lf),
            ("a\rb", Lf),
            ("a", Lf),
            ("\r\n", Crlf),
        ] {
            assert_eq!(LineEnding::of(&Rope::from(text)), is, "{text:?}");
        }
        let text = Rope::from("a\r\nb\n\nc");
        let places = |ending: LineEnding| -> Vec<_> {
            let edits = ending.put_right(&text).into_iter();
            edits.map(|(range, _)| range).collect()
        };
        assert_eq!(places(Crlf), [4..4, 5..5]);
        assert_eq!(places(Lf), [1..2]);
        assert_eq!(places(Mixed), [] as [std::ops::Range<usize>; 0]);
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
        fn the_changes_by_lines_make_the_new_text(
            before in "[ab\n\ré]{0,30}",
            after in "[ab\n\ré]{0,30}",
        ) {
            let edits = changes(&before, &after);
            let mut made = before;
            for (range, text) in edits.iter().rev() {
                made.replace_range(range.clone(), text);
            }
            prop_assert_eq!(made, after);
            for pair in edits.windows(2) {
                prop_assert!(pair[0].0.end <= pair[1].0.start);
            }
        }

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
                    let mut made = before;
                    let new_part = &after[span.start..span.new_end];
                    made.replace_range(span.start..span.old_end, new_part);
                    prop_assert_eq!(&made, &after);
                    prop_assert!(!new_part.is_empty() || span.start < span.old_end);
                }
            }
        }
    }
}
