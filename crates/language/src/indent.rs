//! What one level of indentation is.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Indent {
    Tab,
    Spaces(u8),
}

impl Indent {
    /// How many lines tell enough about a file.
    const LOOKED_AT: usize = 2000;

    /// The indent that the lines of a file are written with, `None` when they do not say. Each line
    /// that is deeper than the one before it is a vote for the difference.
    pub fn of_lines<T: AsRef<str>>(
        lines: impl IntoIterator<Item = T>,
    ) -> Option<Self> {
        let mut votes = BTreeMap::new();
        let mut before = 0;
        for line in lines.into_iter().take(Self::LOOKED_AT) {
            let line = line.as_ref();
            let text = line.trim_start_matches([' ', '\t']);
            // A star goes on with a comment, and is one space further than its start.
            if text.trim().is_empty() || text.starts_with('*') {
                continue;
            }
            if line.starts_with('\t') {
                *votes.entry(0).or_insert(0) += 1;
                before = 0;
                continue;
            }
            let depth = line.len() - text.len();
            let step = depth.saturating_sub(before);
            // One space is an alignment, and so is more than a level of eight.
            if (2..=8).contains(&step) {
                *votes.entry(step).or_insert(0) += 1;
            }
            before = depth;
        }
        // Of two with the same number of votes the smaller one.
        let (step, _) = votes.into_iter().rev().max_by_key(|(_, votes)| *votes)?;
        match u8::try_from(step) {
            Ok(0) | Err(_) => Some(Self::Tab),
            Ok(step) => Some(Self::Spaces(step)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_indent_is_that_of_most_lines() {
        let of = |text: &str| Indent::of_lines(text.lines());
        assert_eq!(of(""), None);
        assert_eq!(of("a\nb\n\nc"), None);
        assert_eq!(of("a\n  b\n    c\nd"), Some(Indent::Spaces(2)));
        assert_eq!(of("a\n    b\n        c"), Some(Indent::Spaces(4)));
        assert_eq!(of("a {\n\tb\n\t\tc\n}"), Some(Indent::Tab));
        // A wrapped line with an alignment of its own does not decide.
        assert_eq!(
            of("a\n    b(c,\n      d)\n    e\nf\n    g"),
            Some(Indent::Spaces(4))
        );
        // The stars of a comment are no indent, and neither are blank lines.
        assert_eq!(
            of("/**\n * a\n * b\n */\nc\n    d"),
            Some(Indent::Spaces(4))
        );
        assert_eq!(of("a\n  \n   \nb"), None);
    }
}
