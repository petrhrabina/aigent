//! What a fuzzy search finds, as places in the text. The matcher counts letters.

use std::cmp::Reverse;

use nucleo::{
    Config, Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};

/// The letters of a text as the matcher takes them.
#[derive(Default)]
struct Letters {
    letters: Vec<char>,
}

impl Letters {
    /// The text for the matcher. [`Utf32Str::new`] counts a letter and what is joined to it as
    /// one, and that costs time.
    fn of<'a>(&'a mut self, text: &'a str) -> Utf32Str<'a> {
        self.letters.clear();
        if text.is_ascii() {
            return Utf32Str::Ascii(text.as_bytes());
        }
        self.letters.extend(text.chars());
        Utf32Str::Unicode(&self.letters)
    }
}

/// The places in `texts` of those `query` finds, the best first and at most `most` of them. They
/// are matched as paths: the start of a name counts more than its middle.
pub fn best<'a>(
    query: &str,
    texts: impl IntoIterator<Item = &'a str>,
    most: usize,
) -> Vec<usize> {
    let texts = texts.into_iter().enumerate();
    if query.is_empty() {
        return texts.take(most).map(|(at, _)| at).collect();
    }
    let pattern = Pattern::new(
        query,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let mut letters = Letters::default();
    let mut found: Vec<_> = texts
        .filter_map(|(at, text)| {
            let score = pattern.score(letters.of(text), &mut matcher)?;
            Some((Reverse(score), text.len(), at))
        })
        .collect();
    // Of two that match as well the shorter one has less that was not asked for.
    found.sort_unstable();
    found.truncate(most);
    found.into_iter().map(|(_, _, at)| at).collect()
}

#[cfg(test)]
mod tests {
    use super::best;

    #[test]
    fn the_best_is_the_first() {
        let texts = ["docs/a/main.md", "src/main.rs", "src/domain.rs", "main.rs"];
        assert_eq!(best("main.rs", texts, 10), [3, 1, 2]);
        assert_eq!(best("main", texts, 2).len(), 2);
        assert_eq!(best("", texts, 2), [0, 1]);
        assert_eq!(best("xyz", texts, 2), [0; 0]);
    }
}
