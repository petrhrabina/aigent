//! Addresses and paths of files in a text, which nobody has marked as links.

use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:(?:https?|ftp|file|ssh|git)://|mailto:)[^\s<>"'`{}|\\^│┃]+"#)
        .expect("the expression is right")
});

/// The place in a file right after its path: `:42:7`, `:42`, `(12,5)`.
static PLACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r":(\d+)(?::(\d+))?\b|\((\d+)(?:, ?(\d+))?\)")
        .expect("the expression is right")
});

/// The line as words after a path: `a.php on line 12`, `"a.py", line 12`.
static WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"["'`]?,? (?:on )?line (\d+)\b"#).expect("the expression is right")
});

/// What can be a path of a file, only the disk tells whether it is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WrittenPath {
    /// Where it is in the text, with the place in the file.
    pub range: Range<usize>,
    /// As it is written.
    pub path: String,
    /// From one.
    pub line: Option<usize>,
    /// From one.
    pub column: Option<usize>,
}

/// All that can be a path with the byte at that place in it, the likeliest first.
pub(crate) fn paths_at(text: &str, at: usize) -> Vec<WrittenPath> {
    // Over the words with the line it is about the path before them.
    let words = WORDS
        .captures_iter(text)
        .filter_map(|it| Some((it.get(0)?.range(), number(it.get(1)))))
        .find(|(range, _)| range.contains(&at) && range.start > 0);
    let inside = match &words {
        Some((range, _)) => text[..range.start]
            .char_indices()
            .next_back()
            .map_or(0, |(last, _)| last),
        None => at,
    };
    let mut found = Vec::new();
    let quoted = ['"', '\'', '`'].map(|quote| between(text, inside, quote));
    for part in quoted.into_iter().flatten().chain(token(text, inside)) {
        add_paths(text, part, &mut found);
    }
    found.retain(|it| it.range.contains(&at));
    found
}

/// What is between two quotes around the place.
fn between(text: &str, at: usize, quote: char) -> Option<Range<usize>> {
    let start = text[..at].rfind(quote)? + quote.len_utf8();
    let end = at + text[at..].find(quote)?;
    (start < end).then_some(start..end)
}

/// What is around the place without a space.
fn token(text: &str, at: usize) -> Option<Range<usize>> {
    let is_edge = |it: char| it.is_whitespace() || "\"'`<>|│┃".contains(it);
    let before = text[..at].char_indices().rev().find(|(_, it)| is_edge(*it));
    let start = before.map_or(0, |(index, it)| index + it.len_utf8());
    let end = text[at..].find(is_edge).map_or(text.len(), |it| at + it);
    (start < end).then_some(start..end)
}

/// Adds the paths that the part of the text can be: with a place in the file, or whole.
fn add_paths(text: &str, part: Range<usize>, found: &mut Vec<WrittenPath>) {
    let written = &text[part.clone()];
    // A folder can have a name in brackets, so it is also taken with them.
    let opened = written.len() - written.trim_start_matches(['(', '[', '{']).len();
    let mut starts = vec![0, opened];
    starts.dedup();
    for start in starts {
        let written = &written[start..];
        let start = part.start + start;
        let mut add = |path: &str, end: usize, line, column| {
            if !path.is_empty() {
                found.push(WrittenPath {
                    range: start..end,
                    path: path.to_string(),
                    line,
                    column,
                });
            }
        };
        let whole = trimmed(written);
        let end = start + whole.len();
        match WORDS.captures(&text[end..]) {
            Some(words) if words.get(0).is_some_and(|it| it.start() == 0) => {
                add(whole, end + words[0].len(), number(words.get(1)), None);
            }
            _ => add(whole, end, None, None),
        }
        for place in PLACE.captures_iter(written) {
            let Some(all) = place.get(0) else {
                continue;
            };
            let line = number(place.get(1).or(place.get(3)));
            let column = number(place.get(2).or(place.get(4)));
            add(&written[..all.start()], start + all.end(), line, column);
        }
    }
}

fn number(found: Option<regex::Match<'_>>) -> Option<usize> {
    found?.as_str().parse().ok()
}

/// The whole path of one that was written in a program in `folder`, without `.` and `..`.
pub(crate) fn whole_path(
    written: &str,
    folder: &Path,
    home: Option<&Path>,
) -> Option<PathBuf> {
    let path = match written.strip_prefix("~/") {
        Some(rest) => home?.join(rest),
        None => folder.join(written),
    };
    let mut whole = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                // Above the root is the root again.
                whole.pop();
            }
            part => whole.push(part),
        }
    }
    Some(whole)
}

/// The address that has the byte at that place in it.
pub(crate) fn address_at(text: &str, at: usize) -> Option<Range<usize>> {
    let found = ADDRESS.find_iter(text).map(|it| {
        let end = it.start() + trimmed(it.as_str()).len();
        it.start()..end
    });
    found.into_iter().find(|it| it.contains(&at))
}

/// Without what belongs to the sentence around it.
fn trimmed(address: &str) -> &str {
    let mut address = address;
    while let Some(last) = address.chars().next_back() {
        let is_extra = match last {
            '.' | ',' | ';' | ':' | '!' | '?' => true,
            // One that was opened in the address is a part of it.
            ')' => address.matches('(').count() < address.matches(')').count(),
            ']' => address.matches('[').count() < address.matches(']').count(),
            _ => false,
        };
        if !is_extra {
            break;
        }
        address = &address[..address.len() - last.len_utf8()];
    }
    address
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(text: &str, at: usize) -> Option<&str> {
        address_at(text, at).map(|it| &text[it])
    }

    #[test]
    fn an_address_is_without_the_sentence_around_it() {
        let text = "see (https://a.cz/b_(c)?d=1), or http://x.y.";
        assert_eq!(address(text, 6), Some("https://a.cz/b_(c)?d=1"));
        assert_eq!(address(text, 40), Some("http://x.y"));
        assert_eq!(address(text, 0), None);
        assert_eq!(address(text, 28), None);
    }

    #[test]
    fn what_has_no_scheme_is_no_address() {
        assert_eq!(address("example.com/a", 3), None);
    }

    /// What is marked at the first place of `under`, and which file and place it is, when only that file
    /// is on the disk.
    fn path(text: &str, under: &str, file: &str) -> Option<(String, String)> {
        let at = text.find(under).unwrap();
        let mut found = paths_at(text, at).into_iter();
        let found = found.find(|it| it.path == file)?;
        let place = [found.line, found.column].into_iter().flatten();
        let place: Vec<_> = place.map(|it| it.to_string()).collect();
        Some((text[found.range].to_string(), place.join(" ")))
    }

    #[test]
    fn a_path_is_known_in_all_the_ways_programs_write_it() {
        let main = "src/main.rs";
        #[rustfmt::skip]
        let written = [
            ("  --> src/main.rs:42:7", "main", main, "src/main.rs:42:7", "42 7"),
            ("at src/main.rs:42.", "main", main, "src/main.rs:42", "42"),
            // The place in the file is a part of the link.
            ("src/main.rs:42:7: error", "42", main, "src/main.rs:42:7", "42 7"),
            ("./a/b.ts(12,5): error", "b.ts", "./a/b.ts", "./a/b.ts(12,5)", "12 5"),
            ("in a.php on line 12", "a.php", "a.php", "a.php on line 12", "12"),
            ("in /b/a.php on line 12", "line", "/b/a.php", "/b/a.php on line 12", "12"),
            ("#0 a.php:12", "a.php", "a.php", "a.php:12", "12"),
            // As `grep -n` prints it, also with a text that begins by a number.
            ("a.c:12:text", "a.c", "a.c", "a.c:12", "12"),
            ("a.c:12:3rd", "a.c", "a.c", "a.c:12", "12"),
            // Without a line, and in a sentence.
            ("see ~/n.md, or", "n.md", "~/n.md", "~/n.md", ""),
            ("(src/main.rs)", "main", main, "src/main.rs", ""),
            ("(src/main.rs:3:1)", "main", main, "src/main.rs:3:1", "3 1"),
            ("Makefile", "file", "Makefile", "Makefile", ""),
            // With a space it has to be in quotes.
            ("open 'a dir/b c.rs' now", "c.rs", "a dir/b c.rs", "a dir/b c.rs", ""),
            ("\"a dir/b.rs:7\"", "dir", "a dir/b.rs", "a dir/b.rs:7", "7"),
            ("File \"a b.py\", line 3, in", "b.py", "a b.py", "a b.py\", line 3", "3"),
            // Brackets in the name itself.
            ("(app)/a(1).tsx:4", "app", "(app)/a(1).tsx", "(app)/a(1).tsx:4", "4"),
            ("app/[id]", "app", "app/[id]", "app/[id]", ""),
            ("b(1)", "b", "b(1)", "b(1)", ""),
            // Brackets around it.
            ("[src/main.rs]", "main", main, "src/main.rs", ""),
            // The line is that of the path right before it.
            ("b.rs in a.php on line 12", "b.rs", "b.rs", "b.rs", ""),
            // Words about a line with nothing before them.
            (" line 12", "line", "line", "line", ""),
        ];
        for (text, under, file, marked, place) in written {
            let expected = Some((marked.to_string(), place.to_string()));
            assert_eq!(path(text, under, file), expected, "{text}");
        }
    }

    #[test]
    fn a_path_is_only_what_is_under_the_mouse() {
        // What `grep` has found in the file is not its name.
        assert_eq!(path("a.c:12:text", "text", "a.c"), None);
        assert_eq!(path("a.c b.c", "b.c", "a.c"), None);
        assert_eq!(paths_at("a  b", 1), [] as [WrittenPath; 0]);
        assert_eq!(paths_at("", 0), [] as [WrittenPath; 0]);
    }

    #[test]
    fn a_path_is_whole_from_the_folder_of_the_shell() {
        let whole = |written| {
            let home = Path::new("/home/me");
            let found = whole_path(written, Path::new("/work/app"), Some(home));
            found.unwrap().to_str().unwrap().to_string()
        };
        assert_eq!(whole("./src/a.rs"), "/work/app/src/a.rs");
        assert_eq!(whole("../b/./a.rs"), "/work/b/a.rs");
        assert_eq!(whole("/etc/hosts"), "/etc/hosts");
        assert_eq!(whole("~/a.md"), "/home/me/a.md");
        assert_eq!(whole_path("~/a.md", Path::new("/work"), None), None);
    }
}
