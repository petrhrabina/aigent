//! Lines of files with marked places in them.

use std::ops::Range;

/// A file and the lines the text was found on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMatches {
    /// The path from `cwd`.
    pub path: String,
    /// In the order of the file.
    pub lines: Vec<LineMatch>,
}

/// A line with all its matches. A long line comes as its parts around them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineMatch {
    /// The number of the line, from one.
    pub line: usize,
    /// How many characters of the line are before `text`.
    pub cut: usize,
    /// The line, or its part.
    pub text: String,
    /// Where in `text` the matches are, in bytes.
    pub ranges: Vec<Range<usize>>,
}

impl LineMatch {
    /// How many bytes of a longer line are kept, and how many of them can be before the match.
    const KEPT: usize = 400;
    const KEPT_BEFORE: usize = 100;

    /// The line `text` with one match, in bytes of it. Of a long line only what is around it.
    #[must_use]
    pub fn around(line: usize, text: &str, range: Range<usize>) -> Self {
        let from = if text.len() > Self::KEPT {
            range.start.saturating_sub(Self::KEPT_BEFORE)
        } else {
            0
        };
        let from = text.floor_char_boundary(from);
        let to = text.floor_char_boundary(from + Self::KEPT);
        let moved = |at: usize| at.clamp(from, to) - from;
        Self {
            line,
            cut: text[..from].chars().count(),
            text: text[from..to].to_string(),
            ranges: vec![moved(range.start)..moved(range.end)],
        }
    }

    /// The column of the first match, from one, and its length, both in characters.
    #[must_use]
    pub fn first(&self) -> (usize, usize) {
        let range = self.ranges.first().cloned().unwrap_or_default();
        let count = |text: &str| text.chars().count();
        let column = self.cut + count(&self.text[..range.start]) + 1;
        (column, count(&self.text[range]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_is_placed_by_the_characters_of_the_whole_line() {
        let found = LineMatch {
            line: 1,
            cut: 10,
            text: "čau žlutý".into(),
            ranges: vec!["čau ".len().."čau žlutý".len()],
        };
        assert_eq!(found.first(), (15, 5));
    }
}
