//! What stands after the opening fence of a code block.
//!
//! The first word is the language. After it, in any order, can be the name of the file the code is
//! from, `[src/main.ts]`, and the lines to highlight, `{1-3,7}`. Other words have no meaning.

use std::ops::RangeInclusive;

/// The parts of an info string.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct CodeInfo {
    pub language: Option<String>,
    /// All that follows the language.
    pub attributes: String,
    pub file_name: Option<String>,
    /// Lines from 1, as they are written.
    pub highlighted: Vec<RangeInclusive<usize>>,
}

/// Reads an info string as it is written in the source, with its backslashes.
pub(crate) fn code_info(info: &str) -> CodeInfo {
    let info = info.trim();
    let starts_with_metadata =
        file_name_at(info).is_some() || lines_at(info).is_some();
    let (language, attributes) = if starts_with_metadata {
        (None, info)
    } else {
        split_info_string(info)
    };
    let mut parsed = CodeInfo {
        language: language.map(unescaped),
        attributes: attributes.to_string(),
        ..CodeInfo::default()
    };
    let mut rest = attributes;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if rest.is_empty() {
            break;
        }
        if let Some((name, end)) = file_name_at(rest) {
            parsed.file_name.get_or_insert(name);
            rest = &rest[end..];
        } else if let Some((lines, end)) = lines_at(rest) {
            parsed.highlighted.extend(lines);
            rest = &rest[end..];
        } else {
            rest = &rest[word_end(rest)..];
        }
    }
    if parsed.language.is_none() {
        parsed.language = parsed
            .file_name
            .as_deref()
            .and_then(extension)
            .map(str::to_string);
    }
    parsed
}

/// The text without the backslashes in front of punctuation.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                out.push(chars.next_if(char::is_ascii_punctuation).unwrap_or('\\'))
            }
            _ => out.push(c),
        }
    }
    out
}

/// The extension of a file name; `None` for `Makefile` and `.gitignore`.
fn extension(file_name: &str) -> Option<&str> {
    std::path::Path::new(file_name).extension()?.to_str()
}

/// The file name in brackets `text` starts with, and the offset after it.
///
/// A backslash escapes a bracket. A bracket inside that something follows does not end the name,
/// so `[tasks/[key].mdx]` is one too, and `[slug]/page.tsx` is none.
fn file_name_at(text: &str) -> Option<(String, usize)> {
    let inside = text.strip_prefix('[')?;
    let mut name = String::new();
    let mut open = 0usize;
    let mut chars = inside.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => match chars.next_if(|(_, next)| next.is_ascii_punctuation()) {
                Some((_, escaped)) => name.push(escaped),
                None => name.push('\\'),
            },
            ']' => {
                let end = 1 + at + 1;
                let after = text[end..].chars().next();
                if after.is_none_or(|next| next.is_whitespace() || next == '{') {
                    let name = name.trim();
                    return (!name.is_empty()).then(|| (name.to_string(), end));
                }
                open = open.checked_sub(1)?;
                name.push(c);
            }
            '[' => {
                open += 1;
                name.push(c);
            }
            _ => name.push(c),
        }
    }
    None
}

/// The lines in braces `text` starts with, and the offset after them. `None` when anything in the
/// braces is not a line or a range of lines.
fn lines_at(text: &str) -> Option<(Vec<RangeInclusive<usize>>, usize)> {
    let inside = text.strip_prefix('{')?;
    let length = inside.find('}')?;
    let line = |text: &str| -> Option<usize> {
        text.trim().parse().ok().filter(|line| *line > 0)
    };
    let lines = inside[..length]
        .split(',')
        .map(|part| {
            let (first, last) = part.split_once('-').unwrap_or((part, part));
            let (first, last) = (line(first)?, line(last)?);
            (first <= last).then_some(first..=last)
        })
        .collect::<Option<Vec<_>>>()?;
    Some((lines, 1 + length + 1))
}

/// The end of the word `text` starts with; white space in quotes is part of it.
fn word_end(text: &str) -> usize {
    let mut quote = None;
    text.char_indices()
        .find(|(_, c)| match quote {
            Some(open) => {
                if *c == open {
                    quote = None;
                }
                false
            }
            None => {
                if matches!(c, '"' | '\'') {
                    quote = Some(*c);
                }
                c.is_whitespace()
            }
        })
        .map_or(text.len(), |(at, _)| at)
}

/// Splits an info string into the language tag and the rest.
///
/// The tag ends at the first whitespace, comma or opening brace, which covers
/// `rust`, `rust,ignore`, `mermaid {theme: dark}` and `js title="x"`.
pub(crate) fn split_info_string(info: &str) -> (Option<&str>, &str) {
    let info = info.trim();
    let end = info
        .find(|c: char| c.is_whitespace() || c == ',' || c == '{')
        .unwrap_or(info.len());
    let (language, rest) = info.split_at(end);
    let rest = rest.strip_prefix(',').unwrap_or(rest).trim();
    ((!language.is_empty()).then_some(language), rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(
        info: &str,
    ) -> (Option<String>, Option<String>, Vec<RangeInclusive<usize>>) {
        let info = code_info(info);
        (info.language, info.file_name, info.highlighted)
    }

    fn some(text: &str) -> Option<String> {
        Some(text.to_string())
    }

    #[test]
    fn metadata_follows_the_language_in_any_order() {
        let expected = (some("ts"), some("src/main.ts"), vec![1..=3, 7..=7]);
        for info in [
            "ts [src/main.ts] {1-3,7}",
            "ts {1-3,7} [src/main.ts]",
            "ts{1-3,7} [src/main.ts]",
            "ts [src/main.ts]{1-3, 7}",
            "ts {1-3} twoslash [src/main.ts] title=\"[no] {9}\" {7}",
        ] {
            assert_eq!(parts(info), expected, "{info}");
        }
        assert_eq!(
            parts("rust,ignore {3,5}"),
            (some("rust"), None, vec![3..=3, 5..=5])
        );
        assert_eq!(parts(""), (None, None, vec![]));
    }

    #[test]
    fn the_extension_of_the_file_gives_the_language() {
        assert_eq!(
            parts("[src/main.ts]"),
            (some("ts"), some("src/main.ts"), vec![])
        );
        assert_eq!(
            parts("{2,4} [a b.rs]"),
            (some("rs"), some("a b.rs"), vec![2..=2, 4..=4])
        );
        assert_eq!(parts("[Makefile]"), (None, some("Makefile"), vec![]));
        assert_eq!(parts("sh [.zshrc]"), (some("sh"), some(".zshrc"), vec![]));
        assert_eq!(parts("[.zshrc]").0, None);
    }

    #[test]
    fn brackets_in_a_file_name() {
        for info in [r"mdx [tasks/[key\].mdx]", "mdx [tasks/[key].mdx]"] {
            assert_eq!(parts(info).1, some("tasks/[key].mdx"), "{info}");
        }
        assert_eq!(parts(r"[\[a\] b.ts] {1}").1, some("[a] b.ts"));
        assert_eq!(parts(r"txt [dir\file.txt]").1, some(r"dir\file.txt"));
        assert_eq!(
            parts("[slug]/page.tsx"),
            (some("[slug]/page.tsx"), None, vec![]),
            "a path stays what it was"
        );
        for info in ["ts []", "ts [ ]", "ts [never closed", "ts [slug]/a.ts"] {
            assert_eq!(parts(info), (some("ts"), None, vec![]), "{info}");
        }
    }

    #[test]
    fn what_is_not_lines_highlights_nothing() {
        for info in [
            "js {.numberLines}",
            "js {5-3}",
            "js {0}",
            "js {}",
            "js {1,a}",
            "js {1",
            "js {theme: dark}",
            "js {-3}",
            "js {99999999999999999999999}",
        ] {
            assert_eq!(parts(info), (some("js"), None, vec![]), "{info}");
        }
    }
}
