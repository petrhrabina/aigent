//! The search for a text in the files of a folder, on the thread that calls it.

use std::io;
use std::ops::Range;
use std::path::Path;
use std::time::{Duration, Instant};

use buffer::OpenFiles;
use floem_rope::Rope;
use grep_matcher::{LineTerminator, Matcher};
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, sinks};

use crate::walk::{self, walked};
use crate::{End, FileMatches, LineMatch, Query};

/// A search with more matches ends. Nobody reads so many, and they have to fit in the memory.
const MOST_MATCHES: usize = 10_000;

/// A larger file is not searched, it is no source.
const LARGEST_FILE: u64 = 20 * 1024 * 1024;

/// How often it tells what it has found. The first match is told at once.
const BATCH: Duration = Duration::from_millis(50);

/// Of a line with more bytes only the parts around the matches are told, such as of minified code.
const LONG_LINE: usize = 200;

/// How many characters are told before the matches in a long line and after them.
const AROUND: usize = 100;

/// A longer match is told only by its beginning.
const LONG_MATCH: usize = 1_000;

/// The query ready to be searched for.
struct Prepared {
    matcher: RegexMatcher,
    searcher: Searcher,
    /// The pattern has to match a line break, such as `a\n`. The lines then keep the `\r` of theirs, and `$`
    /// is not before it.
    names_a_break: bool,
}

impl Prepared {
    /// An error is why the query is wrong, without the query, which belongs to no log.
    fn new(query: &Query) -> Result<Self, String> {
        let mut builder = RegexMatcherBuilder::new();
        builder
            .case_insensitive(!query.is_case_sensitive)
            .word(query.is_whole_word)
            .fixed_strings(!query.is_regex);

        // A matcher that must not match a line break is refused when its pattern needs one.
        let in_lines = builder
            .clone()
            .crlf(true)
            .multi_line(true)
            .build(&query.text);
        let names_a_break = in_lines.is_err();
        let matcher = in_lines
            .or_else(|_| builder.build(&query.text))
            .map_err(|error| reason(&error.to_string()))?;

        let mut searcher = SearcherBuilder::new();
        searcher.binary_detection(BinaryDetection::quit(0));
        if !names_a_break {
            searcher.line_terminator(LineTerminator::crlf());
        }
        Ok(Self {
            matcher,
            searcher: searcher.build(),
            names_a_break,
        })
    }

    /// The lines of the file with a match, at most `most` matches, and whether there are more.
    fn lines(
        &mut self,
        path: &Path,
        open: Option<&Rope>,
        most: usize,
        is_over: &impl Fn() -> bool,
    ) -> (Vec<LineMatch>, bool) {
        let mut lines = Vec::new();
        let (mut left, mut has_more, mut is_text) = (most, false, true);
        let (matcher, names_a_break) = (&self.matcher, self.names_a_break);
        let sink = sinks::Bytes(|number, line| {
            if is_over() {
                return Ok(false);
            }
            let Ok(line) = std::str::from_utf8(line) else {
                is_text = false;
                return Ok(false);
            };
            let line = line.strip_suffix('\n').unwrap_or(line);
            let line = if names_a_break {
                line
            } else {
                line.strip_suffix('\r').unwrap_or(line)
            };
            let mut ranges = ranges(matcher, line)?;
            has_more = ranges.len() > left;
            ranges.truncate(left);
            left -= ranges.len();
            // The searcher counts in 64 bits, as the application does.
            let number = usize::try_from(number).unwrap_or(usize::MAX);
            lines.extend(parts(number, line, &ranges));
            Ok(!has_more)
        });
        let searched = match open {
            Some(text) => {
                let text = text.to_string();
                self.searcher
                    .search_slice(&self.matcher, text.as_bytes(), sink)
            }
            None => self.searcher.search_path(&self.matcher, path, sink),
        };
        match searched {
            // The editor opens only what is text, a click on it would lead nowhere.
            Ok(()) if is_text => (lines, has_more),
            Ok(()) => (Vec::new(), false),
            Err(err) => {
                if err.kind() == io::ErrorKind::NotFound {
                    tracing::debug!("{path:?} is gone before it was searched");
                } else {
                    tracing::warn!("{path:?} could not be searched: {err:#}");
                }
                (Vec::new(), false)
            }
        }
    }
}

/// Why the engine has refused a pattern. Its message shows the pattern too, above the reason.
fn reason(message: &str) -> String {
    let mut lines = message.lines().rev();
    lines
        .find_map(|line| line.strip_prefix("error: "))
        .unwrap_or("the expression cannot be searched for")
        .to_string()
}

/// All matches in the line. Of those that have no letter, as that of `$`, only one, and only when
/// there are no others.
fn ranges(
    matcher: &RegexMatcher,
    line: &str,
) -> Result<Vec<Range<usize>>, io::Error> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut empty = None;
    matcher.find_iter(line.as_bytes(), |found| {
        // An expression can go by bytes.
        let start = line.floor_char_boundary(found.start());
        let end = line.ceil_char_boundary(found.end());
        match ranges.last_mut() {
            // It can be inside of a character.
            _ if found.is_empty() => {
                empty.get_or_insert(start..start);
            }
            Some(last) if start < last.end => last.end = last.end.max(end),
            _ => ranges.push(start..end),
        }
        true
    })?;
    if ranges.is_empty() {
        ranges.extend(empty);
    }
    Ok(ranges)
}

/// The line as it is told of: whole, or of a long one a part for each group of close matches.
fn parts(number: usize, line: &str, ranges: &[Range<usize>]) -> Vec<LineMatch> {
    if ranges.is_empty() {
        return Vec::new();
    }
    if line.len() <= LONG_LINE {
        return vec![LineMatch {
            line: number,
            cut: 0,
            text: line.to_string(),
            ranges: ranges.to_vec(),
        }];
    }
    let mut parts = Vec::new();
    // Up to where the characters are counted, and how many there are.
    let (mut counted, mut column) = (0, 0);
    let mut rest = ranges;
    while let Some(first) = rest.first() {
        let is_close = |it: &&Range<usize>| it.end - first.start <= LONG_LINE;
        let count = rest.iter().take_while(is_close).count().max(1);
        let (group, after) = rest.split_at(count);
        rest = after;

        let before = line[..first.start].char_indices().rev().take(AROUND);
        let from = before.last().map_or(first.start, |(at, _)| at);
        let end = group.last().map_or(first.end, |it| it.end);
        let end = line.floor_char_boundary(end.min(first.start + LONG_MATCH));
        let to = line[end..].char_indices().nth(AROUND);
        let to = to.map_or(line.len(), |(at, _)| end + at);
        column += line[counted..from].chars().count();
        counted = from;
        parts.push(LineMatch {
            line: number,
            cut: column,
            text: line[from..to].to_string(),
            ranges: group
                .iter()
                .map(|it| it.start - from..it.end.min(end) - from)
                .collect(),
        });
    }
    parts
}

/// Searches for the query in the files of the folder, but for those that `left_out` matches, and for
/// one that is open in its text in `open`. What is found goes to `tell` by batches, the last one with why
/// it has ended. A search that `is_over` just stops.
pub(crate) fn run(
    query: &Query,
    folder: &Path,
    left_out: &[String],
    open: &OpenFiles,
    is_over: impl Fn() -> bool,
    mut tell: impl FnMut(Vec<FileMatches>, Option<End>),
) {
    let mut search = match Prepared::new(query) {
        Ok(search) => search,
        Err(reason) => {
            return tell(Vec::new(), Some(End::BadPattern(reason)));
        }
    };
    let mut batch = Vec::new();
    let mut told: Option<Instant> = None;
    let mut left = MOST_MATCHES;
    for entry in walk::entries(folder, left_out, Some(LARGEST_FILE)) {
        if is_over() {
            return;
        }
        let entry = walked(entry);
        let file = entry.filter(|it| it.file_type().is_some_and(|it| it.is_file()));
        if let Some(file) = file {
            let path = file.into_path();
            let (lines, has_more) =
                search.lines(&path, open.text(&path).as_ref(), left, &is_over);
            if !lines.is_empty() {
                left -= lines.iter().map(|it| it.ranges.len()).sum::<usize>();
                let path = path.strip_prefix(folder).unwrap_or(&path);
                let path = path.to_string_lossy().into_owned();
                batch.push(FileMatches { path, lines });
            }
            if has_more {
                return tell(batch, Some(End::Limit));
            }
        }
        if !batch.is_empty() && told.is_none_or(|it| it.elapsed() >= BATCH) {
            tell(std::mem::take(&mut batch), None);
            told = Some(Instant::now());
        }
    }
    if !is_over() {
        tell(batch, Some(End::All));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn query(pattern: &str) -> Query {
        Query {
            text: pattern.to_string(),
            is_case_sensitive: true,
            is_whole_word: false,
            is_regex: false,
        }
    }

    /// A folder with these files and their texts.
    fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let path = folder.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        folder
    }

    type Told = Vec<(Vec<FileMatches>, Option<End>)>;

    fn told(query: &Query, folder: &Path) -> Told {
        told_with(query, folder, &[".git"], &OpenFiles::default())
    }

    fn told_with(
        query: &Query,
        folder: &Path,
        left_out: &[&str],
        open: &OpenFiles,
    ) -> Told {
        let left_out: Vec<_> = left_out.iter().map(ToString::to_string).collect();
        let mut told = Vec::new();
        run(
            query,
            folder,
            &left_out,
            open,
            || false,
            |files, end| {
                told.push((files, end));
            },
        );
        told
    }

    fn paths(told: Told) -> Vec<String> {
        let files = told.into_iter().flat_map(|(files, _)| files);
        files.map(|it| it.path).collect()
    }

    /// The paths from the folder of the files in which the query is.
    fn found(query: &Query, folder: &Path) -> Vec<String> {
        paths(told(query, folder))
    }

    /// The number of each line found in a file with the text, and its first match. The search has to come to
    /// its end.
    fn found_in(text: &str, query: &Query) -> Vec<(usize, String)> {
        lines_in(text, query)
            .into_iter()
            .map(|it| (it.line, it.text[it.ranges[0].clone()].to_string()))
            .collect()
    }

    /// The lines found in a file with the text.
    fn lines_in(text: &str, query: &Query) -> Vec<LineMatch> {
        let folder = folder(&[("a.txt", text)]);
        let told = told(query, folder.path());
        assert_eq!(told.last().unwrap().1, Some(End::All), "{query:?}");
        let files = told.into_iter().flat_map(|(files, _)| files);
        files.flat_map(|it| it.lines).collect()
    }

    fn regex(pattern: &str) -> Query {
        Query {
            is_regex: true,
            ..query(pattern)
        }
    }

    fn whole_word(query: Query) -> Query {
        Query {
            is_whole_word: true,
            ..query
        }
    }

    /// As [`found_in`] gives it.
    fn at<const N: usize>(lines: [(usize, &str); N]) -> Vec<(usize, String)> {
        lines.map(|(line, text)| (line, text.to_string())).to_vec()
    }

    #[test]
    fn matches_of_a_long_line_are_told_in_their_true_places() {
        // How many characters are before each match, and how many after the last one.
        let layouts: [(&[usize], usize); 6] = [
            (&[0], 500),
            (&[500], 0),
            (&[500], 500),
            (&[0, 400, 5, 400], 0),
            (&[90, 110, 30, 20, 20, 300], 10),
            (&[1, 1, 1, 1, 1, 1, 1], 300),
        ];
        for (gaps, end) in layouts {
            let filler =
                |count| "é😀".chars().cycle().take(count).collect::<String>();
            let (mut line, mut places) = (String::new(), Vec::new());
            for gap in gaps {
                line += &filler(*gap);
                places.push(line.chars().count());
                line += "žluť";
            }
            line += &filler(end);

            let mut told = Vec::new();
            for part in lines_in(&format!("no\n{line}\n"), &query("žluť")) {
                assert_eq!(part.line, 2);
                let length = part.text.chars().count();
                let own: String = line.chars().skip(part.cut).take(length).collect();
                assert_eq!(part.text, own, "{gaps:?}");
                let column = |byte| part.text[..byte].chars().count();
                for range in &part.ranges {
                    assert_eq!(&part.text[range.clone()], "žluť");
                    told.push(part.cut + column(range.start));
                }
                // Nothing but the matches that are close, and a little around them.
                let (first, last) = (&part.ranges[0], part.ranges.last().unwrap());
                assert!(last.end - first.start <= LONG_LINE, "{gaps:?}");
                assert!(column(first.start) <= AROUND, "{gaps:?}");
                assert!(length - column(last.end) <= AROUND, "{gaps:?}");
            }
            assert_eq!(told, places, "{gaps:?}");
        }
    }

    #[test]
    fn a_match_that_takes_a_whole_long_line_is_cut() {
        let folder = folder(&[("a.txt", &"é".repeat(100_000))]);
        let query = Query {
            is_regex: true,
            ..query(".*")
        };
        let told = told(&query, folder.path());
        let line = &told[0].0[0].lines[0];
        assert!(line.text.len() < 2 * LONG_MATCH, "{}", line.text.len());
        assert_eq!(line.ranges, [0..LONG_MATCH]);
    }

    #[test]
    fn all_matches_of_a_line_are_told() {
        let folder = folder(&[("a.txt", "total = Total(total)\nno\ntotals")]);
        let ranges = |query: Query| -> Vec<_> {
            let told = told(&query, folder.path());
            let files = told.into_iter().flat_map(|(files, _)| files);
            files
                .flat_map(|it| it.lines)
                .map(|it| (it.line, it.ranges))
                .collect()
        };
        assert_eq!(
            ranges(query("total")),
            [(1, vec![0..5, 14..19]), (3, vec![0..5])]
        );
        let any_case = Query {
            is_case_sensitive: false,
            is_whole_word: true,
            ..query("TOTAL")
        };
        assert_eq!(ranges(any_case), [(1, vec![0..5, 8..13, 14..19])]);
        let regex = Query {
            is_regex: true,
            ..query("[tT]otal[s(]")
        };
        assert_eq!(ranges(regex), [(1, vec![8..14]), (3, vec![0..6])]);
    }

    #[test]
    fn no_expression_ends_a_search_too_soon() {
        let long = "é😀 ".repeat(200);
        let text = format!("é😀 a\n\n\r\nžluť\r\n{long}\nend é");
        for pattern in [
            "",
            "a*",
            "^",
            "$",
            "^$",
            r"\b",
            r"\B",
            "(a|)",
            "|a",
            "[^a]",
            r"\W",
            r"\s",
            r"(?s).",
            r"(?s).*",
            r"(?-u:.)",
            r"(?-u:\xC3)",
            r"(?-u:[^a])",
            r"(?-u:\b)",
            r"\n",
            r"\r",
            r"\r\n",
            r"\n*",
            r"[\n]é",
            r"\z",
            r"\A",
        ] {
            for query in [regex(pattern), whole_word(regex(pattern))] {
                let lines = lines_in(&text, &query);
                assert!(lines.is_sorted_by_key(|it| it.line), "{query:?}");
            }
        }
    }

    #[test]
    fn an_expression_by_bytes_gives_whole_characters() {
        assert_eq!(found_in("é", &regex(r"(?-u:\xA9)")), at([(1, "é")]));
    }

    #[test]
    fn a_plain_text_has_no_signs_of_an_expression() {
        assert_eq!(found_in("abc\na.c", &query("a.c")), at([(2, "a.c")]));
        assert_eq!(found_in("a\nb$", &query("$")), at([(2, "$")]));
        assert_eq!(found_in("n\n\\n", &query(r"\n")), at([(2, r"\n")]));
        let expression = regex("a.c");
        assert_eq!(
            found_in("abc\na.c", &expression),
            at([(1, "abc"), (2, "a.c")])
        );
    }

    #[test]
    fn a_whole_word_is_not_a_part_of_another() {
        let text = "theés\nun theé\nthe\ntheé, 2\notheé";
        let word = whole_word(query("theé"));
        assert_eq!(found_in(text, &word), at([(2, "theé"), (4, "theé")]));
        assert_eq!(found_in(text, &whole_word(query("the"))), at([(3, "the")]));
        // A text that does not end in a letter.
        let sign = whole_word(query("c++"));
        assert_eq!(found_in("in c++ and\nabc++", &sign), at([(1, "c++")]));
        let either = whole_word(regex("the|un"));
        assert_eq!(found_in(text, &either), at([(2, "un"), (3, "the")]));
    }

    #[test]
    fn a_break_is_no_part_of_its_line() {
        for line_break in ["\n", "\r\n"] {
            let text = ["ab", "", "cb", ""].join(line_break);
            let found = |pattern| found_in(&text, &regex(pattern));
            assert_eq!(found("b$"), at([(1, "b"), (3, "b")]), "{line_break:?}");
            assert_eq!(found("^$"), at([(2, "")]), "{line_break:?}");
            for pattern in [r"\s", "[^abc]", r"(?s)b."] {
                assert_eq!(found(pattern), at([]), "{pattern} {line_break:?}");
            }
        }
    }

    /// The crate `regex` is asked for each line on its own.
    #[test]
    fn the_same_lines_are_found_as_one_by_one() {
        let lines = ["", "a", "é ab", "xa😀a"];
        let mut texts = Vec::new();
        for (first, second, third) in lines
            .iter()
            .flat_map(|a| lines.iter().map(move |b| (a, b)))
            .flat_map(|(a, b)| lines.iter().map(move |c| (a, b, c)))
        {
            for one in ["\n", "\r\n"] {
                for two in ["\n", "\r\n"] {
                    for end in ["", "\n", "\r\n"] {
                        texts.push(format!("{first}{one}{second}{two}{third}{end}"));
                    }
                }
            }
        }
        let names: Vec<_> = (0..texts.len()).map(|it| format!("{it:04}")).collect();
        let files: Vec<_> = names
            .iter()
            .zip(&texts)
            .map(|(name, text)| (name.as_str(), text.as_str()))
            .collect();
        let folder = folder(&files);

        for pattern in [
            "a", "a$", "^a", "a+b?", "x*", "a*", "^$", "$", r"\s", r"\S+$", "[^a]",
            r"\bb?", "(a|)", "é.", r"\w\W", "(?i)B", ".", ".*",
        ] {
            let alone = regex::Regex::new(pattern).unwrap();
            let mut expected = Vec::new();
            for (name, text) in &files {
                for (number, line) in text.split_inclusive('\n').enumerate() {
                    let line = line.strip_suffix('\n').unwrap_or(line);
                    let line = line.strip_suffix('\r').unwrap_or(line);
                    // One without a letter is told only when there is no other.
                    let mut all = alone.find_iter(line).map(|it| it.as_str());
                    let first = alone.find(line).map(|it| it.as_str());
                    if let Some(found) = all.find(|it| !it.is_empty()).or(first) {
                        expected.push((*name, number + 1, found.to_string()));
                    }
                }
            }
            let told = told(&regex(pattern), folder.path());
            assert_eq!(told.last().unwrap().1, Some(End::All), "{pattern}");
            let files = told.iter().flat_map(|(files, _)| files);
            let found: Vec<_> = files
                .flat_map(|file| {
                    file.lines.iter().map(|it| {
                        let first = it.text[it.ranges[0].clone()].to_string();
                        (file.path.as_str(), it.line, first)
                    })
                })
                .collect();
            assert_eq!(found.len(), expected.len(), "{pattern}");
            for (found, expected) in found.iter().zip(&expected) {
                assert_eq!(found, expected, "{pattern}");
            }
        }
    }

    /// A file is searched line by line, so nothing is found over a break, and the rest of the expression still is.
    #[test]
    fn an_expression_with_a_line_break_is_no_mistake() {
        let text = "a\nx\r\na";
        for (pattern, expected) in [
            (r"a\n", at([])),
            (r"\r\n", at([])),
            (r"[\n]x", at([])),
            (r"a\n|x", at([(2, "x")])),
            (r"a\n?", at([(1, "a"), (3, "a")])),
            // So the lines with the breaks of Windows are found.
            (r"\r", at([(2, "\r")])),
        ] {
            assert_eq!(found_in(text, &regex(pattern)), expected, "{pattern}");
        }
        let folder = folder(&[("a.txt", text)]);
        let end = End::BadPattern("unclosed group".to_string());
        assert_eq!(told(&regex(r"a\n("), folder.path()), [(vec![], Some(end))]);
    }

    #[test]
    fn a_wrong_expression_says_why_and_not_what_it_was() {
        let folder = folder(&[("a.txt", "secret(")]);
        let wrong = Query {
            is_regex: true,
            ..query("secret(")
        };
        let end = End::BadPattern("unclosed group".to_string());
        assert_eq!(told(&wrong, folder.path()), [(vec![], Some(end))]);
        // The same text is no mistake when it is no expression.
        assert_eq!(found(&query("secret("), folder.path()), ["a.txt"]);
    }

    #[test]
    fn the_first_match_is_told_at_once_and_the_rest_by_batches() {
        let names: Vec<_> = (100..400).map(|it| format!("{it}.txt")).collect();
        let files: Vec<_> = names.iter().map(|it| (it.as_str(), "needle")).collect();
        let folder = folder(&files);
        let told = told(&query("needle"), folder.path());
        assert_eq!(told[0].0.len(), 1);
        assert!(told.len() < names.len(), "each file is told on its own");
        let ends: Vec<_> = told.iter().filter_map(|(_, end)| end.clone()).collect();
        assert_eq!(ends, [End::All]);
        assert!(told.last().unwrap().1.is_some(), "the end is the last");
        assert_eq!(paths(told), names);
    }

    #[test]
    fn a_search_ends_at_the_limit_and_says_that_there_is_more() {
        let exactly = "ab ".repeat(10) + "\n";
        let exactly = exactly.repeat(MOST_MATCHES / 10);
        let count = |text: &str| {
            let folder = folder(&[("a.txt", text), ("b.txt", "nothing")]);
            let told = told(&query("ab"), folder.path());
            let end = told.last().unwrap().1.clone().unwrap();
            let files = told.iter().flat_map(|(files, _)| files);
            let lines = files.flat_map(|it| &it.lines);
            (lines.map(|it| it.ranges.len()).sum::<usize>(), end)
        };
        assert_eq!(count(&exactly), (MOST_MATCHES, End::All));
        let more = exactly + "ab";
        assert_eq!(count(&more), (MOST_MATCHES, End::Limit));
    }

    #[test]
    fn a_search_that_is_over_stops_and_says_nothing() {
        let folder = folder(&[
            ("a.txt", "needle"),
            ("b.txt", "needle"),
            ("c.txt", "needle"),
        ]);
        let is_over = Cell::new(false);
        let mut batches = 0;
        run(
            &query("needle"),
            folder.path(),
            &[],
            &OpenFiles::default(),
            || is_over.get(),
            |_, end| {
                assert_eq!(end, None);
                batches += 1;
                is_over.set(true);
            },
        );
        assert_eq!(batches, 1);
    }

    #[test]
    fn what_git_ignores_and_what_is_no_text_is_left_out() {
        let folder = folder(&[
            (".git/config", "needle"),
            (".github/ci.yml", "needle"),
            (".gitignore", "/target\n*.log\n"),
            ("a.log", "needle"),
            ("app/.gitignore", "local"),
            ("app/local", "needle"),
            ("app/main.rs", "needle"),
            ("target/out.rs", "needle"),
            ("zero.bin", "needle\0"),
        ]);
        let path = folder.path();
        fs::write(path.join("latin.txt"), b"needle\nneedle \xe9").unwrap();
        assert_eq!(
            found(&query("needle"), path),
            [".github/ci.yml", "app/main.rs"]
        );
        let all: Vec<_> = walk::files(path, &[".git".to_string()])
            .map(|it| it.strip_prefix(path).unwrap().to_str().unwrap().to_string())
            .collect();
        assert_eq!(
            all,
            [
                ".github/ci.yml",
                ".gitignore",
                "app/.gitignore",
                "app/main.rs",
                "latin.txt",
                "zero.bin"
            ]
        );
        // The rules of the repository hold in a folder of it, and not above the repository.
        fs::create_dir(path.join("app/logs")).unwrap();
        fs::write(path.join("app/logs/b.log"), "needle").unwrap();
        assert_eq!(found(&query("needle"), &path.join("app")), ["main.rs"]);
        fs::remove_dir_all(path.join(".git")).unwrap();
        assert_eq!(
            found(&query("needle"), &path.join("app")),
            ["logs/b.log", "main.rs"]
        );
    }

    #[test]
    fn the_user_says_what_is_left_out() {
        let folder =
            folder(&[("a.txt", "x"), ("b.log", "x"), ("docs/out/c.txt", "x")]);
        let left = |patterns: &[&str]| -> Vec<_> {
            let open = OpenFiles::default();
            let found = told_with(&query("x"), folder.path(), patterns, &open);
            let found = paths(found);
            let patterns: Vec<_> =
                patterns.iter().map(ToString::to_string).collect();
            let listed: Vec<_> = walk::files(folder.path(), &patterns).collect();
            assert_eq!(
                listed.len(),
                found.len(),
                "{patterns:?} {listed:?} {found:?}"
            );
            found
        };
        assert_eq!(left(&[]), ["a.txt", "b.log", "docs/out/c.txt"]);
        assert_eq!(left(&["*.log", "/docs/out"]), ["a.txt"]);
        // A pattern that is none does not take the others with it.
        assert_eq!(left(&["a[", "out"]), ["a.txt", "b.log"]);
    }

    #[test]
    fn an_open_file_is_searched_as_it_is_in_the_app() {
        let folder = folder(&[("a.txt", "old"), ("b.txt", "old")]);
        let open = OpenFiles::default();
        let file = open.open(&folder.path().join("a.txt"), Rope::from("one\nnew"));
        let lines = |text| {
            let told = told_with(&query(text), folder.path(), &[], &open);
            let files = told.into_iter().flat_map(|(files, _)| files);
            files
                .map(|it| (it.path, it.lines[0].line))
                .collect::<Vec<_>>()
        };
        let at = |path: &str, line| (path.to_string(), line);
        assert_eq!(lines("new"), [at("a.txt", 2)]);
        assert_eq!(lines("old"), [at("b.txt", 1)]);
        drop(file);
        assert_eq!(lines("old"), [at("a.txt", 1), at("b.txt", 1)]);
    }
}
