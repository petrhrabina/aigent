//! The files of a folder and a search for a text in them.

use std::{
    collections::HashMap,
    io,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use floem_rope::{Rope, find::is_multiline_regex};
use grep_matcher::{LineTerminator, Matcher};
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, sinks};
use ignore::{
    WalkBuilder,
    gitignore::{Gitignore, GitignoreBuilder},
};
use rpc::proxy::{FoundFile, FoundLine, SearchEnd};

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

/// The files under the folder in the order of their names, without those that git ignores. The
/// hidden ones are there, projects have their settings in them.
pub(crate) fn files(
    folder: &Path,
    left_out: &[String],
) -> impl Iterator<Item = PathBuf> + use<> {
    walk(folder, left_out, None)
        .filter_map(walked)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .map(ignore::DirEntry::into_path)
}

/// What the user wants to see in no list of files.
pub struct LeftOut(Gitignore);

impl LeftOut {
    /// The patterns are as in a `.gitignore` in the folder. One that is none is left out of them.
    pub fn new(folder: &Path, patterns: &[String]) -> Self {
        let mut rules = GitignoreBuilder::new(folder);
        for pattern in patterns {
            if let Err(err) = rules.add_line(None, pattern) {
                tracing::warn!(
                    "a pattern of files that are left out is wrong: {err:#}"
                );
            }
        }
        Self(rules.build().unwrap_or_else(|err| {
            tracing::warn!("no files of {folder:?} are left out: {err:#}");
            Gitignore::empty()
        }))
    }

    #[must_use]
    pub fn has(&self, path: &Path, is_folder: bool) -> bool {
        self.0.matched(path, is_folder).is_ignore()
    }
}

fn walk(folder: &Path, left_out: &[String], largest: Option<u64>) -> ignore::Walk {
    // The rules above the folder hold when it is a part of a repository. Elsewhere they are of
    // something else: a `.gitignore` of the home folder can leave out all that is in it.
    let is_in_repository = folder.ancestors().any(|it| it.join(".git").exists());
    let mut walk = WalkBuilder::new(folder);
    walk.hidden(false)
        .parents(is_in_repository)
        .require_git(false)
        .sort_by_file_name(std::cmp::Ord::cmp);
    let left_out = LeftOut::new(folder, left_out);
    walk.filter_entry(move |entry| {
        let is_folder = entry.file_type().is_some_and(|kind| kind.is_dir());
        if entry.depth() == 0 {
            return true;
        }
        // The walk has a limit of its own, but with that it asks nobody else about a file.
        let is_large = |most| entry.metadata().is_ok_and(|it| it.len() > most);
        let is_large = !is_folder && largest.is_some_and(is_large);
        !is_large && !left_out.has(entry.path(), is_folder)
    });
    walk.build()
}

/// The entry of a walk through folders, or `None` with the error logged for one that could not
/// be read. One that is just gone is no fault.
pub(crate) fn walked(
    entry: Result<ignore::DirEntry, ignore::Error>,
) -> Option<ignore::DirEntry> {
    match entry {
        Ok(entry) => Some(entry),
        Err(err) => {
            let is_gone = err
                .io_error()
                .is_some_and(|err| err.kind() == io::ErrorKind::NotFound);
            if is_gone {
                tracing::debug!("a path is left out of the walk: {err:#}");
            } else {
                tracing::warn!("a path is left out of the walk: {err:#}");
            }
            None
        }
    }
}

/// Which searches of one folder still run: those whose number is not under this one. The app gives
/// a greater number to each new search, so it does not matter in which order its messages come.
#[derive(Default)]
pub(crate) struct Searches(Arc<AtomicU64>);

impl Searches {
    /// Ends the older ones. The result says whether the new one is over too.
    pub(crate) fn start(&self, search: u64) -> impl Fn() -> bool + Send + use<> {
        self.0.fetch_max(search, Ordering::SeqCst);
        let oldest = self.0.clone();
        move || oldest.load(Ordering::Relaxed) > search
    }

    pub(crate) fn stop(&self, search: u64) {
        self.0.fetch_max(search.saturating_add(1), Ordering::SeqCst);
    }

    pub(crate) fn stop_all(&self) {
        self.0.store(u64::MAX, Ordering::SeqCst);
    }
}

pub(crate) struct Query {
    pub pattern: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub is_regex: bool,
    pub left_out: Vec<String>,
}

/// The query ready to be searched for.
struct Search {
    matcher: RegexMatcher,
    searcher: Searcher,
    /// The pattern names a line break itself.
    names_a_break: bool,
}

impl Search {
    /// The error is why the expression is wrong, without its text: that belongs to no log.
    fn new(query: &Query) -> Result<Self, String> {
        let Query {
            pattern, is_regex, ..
        } = query;
        let build = |without_break: bool| {
            let mut matcher = RegexMatcherBuilder::new();
            matcher
                .case_insensitive(!query.case_sensitive)
                .word(query.whole_word);
            if without_break {
                matcher.crlf(true).multi_line(true);
            }
            if *is_regex {
                matcher.build(pattern)
            } else {
                matcher.build_literals(&[&regex::escape(pattern)])
            }
        };
        let names_a_break = *is_regex && is_multiline_regex(pattern);
        let matcher = if names_a_break {
            build(false)
        } else {
            // Refused for a pattern that has a break in another way.
            build(true).or_else(|_| build(false))
        };
        let matcher = matcher.map_err(|error| {
            let error = error.to_string();
            let reason = error
                .lines()
                .rev()
                .find_map(|it| it.strip_prefix("error: "));
            reason.unwrap_or("it is not valid or too large").to_string()
        })?;
        let searcher = SearcherBuilder::new()
            .line_terminator(if names_a_break {
                LineTerminator::default()
            } else {
                LineTerminator::crlf()
            })
            // A file with a zero byte is no text.
            .binary_detection(BinaryDetection::quit(0))
            .build();
        Ok(Self {
            matcher,
            searcher,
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
    ) -> (Vec<FoundLine>, bool) {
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
fn parts(number: usize, line: &str, ranges: &[Range<usize>]) -> Vec<FoundLine> {
    if ranges.is_empty() {
        return Vec::new();
    }
    if line.len() <= LONG_LINE {
        return vec![FoundLine {
            line: number,
            column: 0,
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
        parts.push(FoundLine {
            line: number,
            column,
            text: line[from..to].to_string(),
            ranges: group
                .iter()
                .map(|it| it.start - from..it.end.min(end) - from)
                .collect(),
        });
    }
    parts
}

/// Searches for the query in the files of the folder, for one that is open in its text in `open`.
/// What is found goes to `tell` by batches, the last one with why it has ended. A search that
/// `is_over` just stops.
pub(crate) fn run(
    query: &Query,
    folder: Option<&Path>,
    open: &HashMap<PathBuf, Rope>,
    is_over: impl Fn() -> bool,
    mut tell: impl FnMut(Vec<FoundFile>, Option<SearchEnd>),
) {
    let mut search = match Search::new(query) {
        Ok(search) => search,
        Err(reason) => {
            return tell(Vec::new(), Some(SearchEnd::BadPattern(reason)));
        }
    };
    let mut batch = Vec::new();
    let mut told: Option<Instant> = None;
    let mut left = MOST_MATCHES;
    let entries = folder.map(|it| walk(it, &query.left_out, Some(LARGEST_FILE)));
    for entry in entries.into_iter().flatten() {
        if is_over() {
            return;
        }
        let entry = walked(entry);
        let file = entry.filter(|it| it.file_type().is_some_and(|it| it.is_file()));
        if let Some(file) = file {
            let path = file.into_path();
            let (lines, has_more) =
                search.lines(&path, open.get(&path), left, &is_over);
            if !lines.is_empty() {
                left -= lines.iter().map(|it| it.ranges.len()).sum::<usize>();
                batch.push(FoundFile { path, lines });
            }
            if has_more {
                return tell(batch, Some(SearchEnd::Limit));
            }
        }
        if !batch.is_empty() && told.is_none_or(|it| it.elapsed() >= BATCH) {
            tell(std::mem::take(&mut batch), None);
            told = Some(Instant::now());
        }
    }
    if !is_over() {
        tell(batch, Some(SearchEnd::All));
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn query(pattern: &str) -> Query {
        Query {
            pattern: pattern.to_string(),
            case_sensitive: true,
            whole_word: false,
            is_regex: false,
            left_out: vec![".git".to_string()],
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

    type Told = Vec<(Vec<FoundFile>, Option<SearchEnd>)>;

    fn told(query: &Query, folder: &Path, open: &HashMap<PathBuf, Rope>) -> Told {
        let mut told = Vec::new();
        run(
            query,
            Some(folder),
            open,
            || false,
            |files, end| {
                told.push((files, end));
            },
        );
        told
    }

    /// The paths from the folder of the files in which the query is.
    fn found(query: &Query, folder: &Path) -> Vec<String> {
        let told = told(query, folder, &HashMap::new());
        let files = told.into_iter().flat_map(|(files, _)| files);
        let path = |it: FoundFile| {
            let path = it.path.strip_prefix(folder).unwrap();
            path.to_str().unwrap().to_string()
        };
        files.map(path).collect()
    }

    /// Each line on which `pattern` is found, with the first that is found there.
    fn found_in(
        text: &str,
        pattern: &str,
        whole_word: bool,
        is_regex: bool,
    ) -> Vec<(usize, String)> {
        let folder = folder(&[("a.txt", text)]);
        let query = Query {
            whole_word,
            is_regex,
            ..query(pattern)
        };
        let told = told(&query, folder.path(), &HashMap::new());
        assert_eq!(told.last().unwrap().1, Some(SearchEnd::All), "{pattern:?}");
        let files = told.into_iter().flat_map(|(files, _)| files);
        files
            .flat_map(|it| it.lines)
            .map(|it| (it.line, it.text[it.ranges[0].clone()].to_string()))
            .collect()
    }

    #[test]
    fn a_match_in_a_long_line_is_told_of_by_its_place_in_what_is_shown() {
        let (before, after) = ("\u{4e2d}a".repeat(200), " \u{f6}".repeat(200));
        for line in [
            format!("{before}needle{after}"),
            format!("needle{after}"),
            format!("{before}needle"),
            "\u{f6} needle".to_string(),
            format!("needle needle{after}needle{after}needle"),
        ] {
            let folder = folder(&[("a.txt", &line)]);
            let told = told(&query("needle"), folder.path(), &HashMap::new());
            let mut places = Vec::new();
            for part in &told[0].0[0].lines {
                assert!(part.text.chars().count() <= 2 * AROUND + LONG_LINE);
                for range in &part.ranges {
                    assert_eq!(&part.text[range.clone()], "needle");
                    let inside = part.text[..range.start].chars().count();
                    places.push(part.column + inside);
                }
            }
            let expected = line
                .match_indices("needle")
                .map(|(at, _)| line[..at].chars().count());
            assert_eq!(places, expected.collect::<Vec<_>>());
        }
    }

    #[test]
    fn a_match_that_takes_a_whole_long_line_is_cut() {
        let folder = folder(&[("a.txt", &"é".repeat(100_000))]);
        let query = Query {
            is_regex: true,
            ..query(".*")
        };
        let told = told(&query, folder.path(), &HashMap::new());
        let line = &told[0].0[0].lines[0];
        assert!(line.text.len() < 2 * LONG_MATCH, "{}", line.text.len());
        assert_eq!(line.ranges, [0..LONG_MATCH]);
    }

    #[test]
    fn all_matches_of_a_line_are_told() {
        let folder = folder(&[("a.txt", "total = Total(total)\nno\ntotals")]);
        let ranges = |query: Query| -> Vec<_> {
            let told = told(&query, folder.path(), &HashMap::new());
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
            case_sensitive: false,
            whole_word: true,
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
    fn a_search_of_the_files_ends_with_any_pattern() {
        let long = format!("{}é{}", "中".repeat(90), "文".repeat(90));
        let text = format!("a café b\ncafés\nx中文\n\nfoo\n{long}\nend");
        for whole in [false, true] {
            for pattern in [
                "x*",
                "a|",
                "|a",
                "foo$",
                "^",
                "$",
                "^$",
                "é$",
                "[^a]",
                "\\b",
                "\\s",
                "é",
                "\\W",
                "(?m)$",
                "中*",
                "\\n",
                "(?s).",
                "(?-u:.)",
                "(?-u:\\xc3)",
            ] {
                found_in(&text, pattern, whole, true);
            }
        }
        let found =
            |pattern, whole, is_regex| found_in(&text, pattern, whole, is_regex);
        assert_eq!(found("café", true, false), [(1, "café".to_string())]);
        assert_eq!(found("foo$", false, true), [(5, "foo".to_string())]);
        assert_eq!(found("é", false, false).len(), 3);
    }

    #[test]
    fn a_line_of_a_file_is_searched_without_its_break() {
        for text in ["foo\na foo\n", "foo\r\na foo\r\n"] {
            let found = |pattern| found_in(text, pattern, false, true);
            let both = [1, 2].map(|line| (line, "foo".to_string()));
            assert_eq!(found("foo$"), both, "{text:?}");
            assert_eq!(found("\\s"), [(2, " ".to_string())], "{text:?}");
            assert_eq!(found("[^ao]$"), [], "{text:?}");
        }
    }

    #[test]
    fn a_search_of_the_files_finds_what_each_line_alone_has() {
        let lines = ["", "foo", "a foo;", "\tb ", " ", "café {", "}", "foo"];
        for (end, last) in [("\n", ""), ("\n", "\n"), ("\r\n", ""), ("\r\n", "\r\n")]
        {
            let text = lines.join(end) + last;
            for pattern in [
                "foo",
                "foo$",
                "^foo",
                "^foo$",
                "^$",
                "^",
                "$",
                "x*",
                ";$",
                "\\s",
                "\\s$",
                "^\\s*$",
                "\\s+",
                "\\S$",
                "[^a]$",
                "[^o]",
                "\\W$",
                "\\{\\s*$",
                ".",
                "(?s).$",
                "\\bfoo\\b",
                "\\Bo",
                "\\x{e9}",
                "o|$",
            ] {
                let regex = regex::Regex::new(pattern).unwrap();
                let expected: Vec<_> = (1..)
                    .zip(lines)
                    .filter_map(|(n, line)| {
                        Some((n, regex.find(line)?.as_str().to_string()))
                    })
                    .collect();
                let found = found_in(&text, pattern, false, true);
                assert_eq!(found, expected, "{pattern:?} in {text:?}");
            }
        }
    }

    #[test]
    fn a_wrong_expression_says_why_and_not_what_it_was() {
        let folder = folder(&[("a.txt", "secret(")]);
        let wrong = Query {
            is_regex: true,
            ..query("secret(")
        };
        let end = SearchEnd::BadPattern("unclosed group".to_string());
        assert_eq!(
            told(&wrong, folder.path(), &HashMap::new()),
            [(vec![], Some(end))]
        );
        // The same text is no mistake when it is no expression.
        assert_eq!(found(&query("secret("), folder.path()), ["a.txt"]);
    }

    #[test]
    fn the_first_match_is_told_at_once_and_the_rest_by_batches() {
        let names: Vec<_> = (100..400).map(|it| format!("{it}.txt")).collect();
        let files: Vec<_> = names.iter().map(|it| (it.as_str(), "needle")).collect();
        let folder = folder(&files);
        let told = told(&query("needle"), folder.path(), &HashMap::new());
        assert_eq!(told[0].0.len(), 1);
        assert!(told.len() < names.len(), "each file is told on its own");
        let ends: Vec<_> = told.iter().filter_map(|(_, end)| end.clone()).collect();
        assert_eq!(ends, [SearchEnd::All]);
        assert!(told.last().unwrap().1.is_some(), "the end is the last");
        let paths = told.into_iter().flat_map(|(files, _)| files);
        let paths: Vec<_> = paths.map(|it| it.path).collect();
        let expected: Vec<_> =
            names.iter().map(|it| folder.path().join(it)).collect();
        assert_eq!(paths, expected);
    }

    #[test]
    fn a_search_ends_at_the_limit_and_says_that_there_is_more() {
        let exactly = "ab ".repeat(10) + "\n";
        let exactly = exactly.repeat(MOST_MATCHES / 10);
        let count = |text: &str| {
            let folder = folder(&[("a.txt", text), ("b.txt", "nothing")]);
            let told = told(&query("ab"), folder.path(), &HashMap::new());
            let end = told.last().unwrap().1.clone().unwrap();
            let files = told.iter().flat_map(|(files, _)| files);
            let lines = files.flat_map(|it| &it.lines);
            (lines.map(|it| it.ranges.len()).sum::<usize>(), end)
        };
        assert_eq!(count(&exactly), (MOST_MATCHES, SearchEnd::All));
        let more = exactly + "ab";
        assert_eq!(count(&more), (MOST_MATCHES, SearchEnd::Limit));
    }

    #[test]
    fn a_search_that_is_over_stops_and_says_nothing() {
        let folder = folder(&[
            ("a.txt", "needle"),
            ("b.txt", "needle"),
            ("c.txt", "needle"),
        ]);
        let searches = Searches::default();
        let is_over = searches.start(1);
        let mut batches = 0;
        run(
            &query("needle"),
            Some(folder.path()),
            &HashMap::new(),
            &is_over,
            |_, end| {
                assert_eq!(end, None);
                batches += 1;
                assert!(!searches.start(2)());
            },
        );
        assert_eq!(batches, 1);
        // A message to stop that came before the one to start.
        searches.stop(3);
        assert!(searches.start(3)() && !searches.start(4)());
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
        let all: Vec<_> = files(path, &[".git".to_string()])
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
            let patterns: Vec<_> =
                patterns.iter().map(ToString::to_string).collect();
            let path = |it: FoundFile| {
                let path = it.path.strip_prefix(folder.path()).unwrap();
                path.to_str().unwrap().to_string()
            };
            let query = Query {
                left_out: patterns.clone(),
                ..query("x")
            };
            let told = told(&query, folder.path(), &HashMap::new());
            let found: Vec<_> =
                told.into_iter().flat_map(|(it, _)| it).map(path).collect();
            let listed = files(folder.path(), &patterns);
            let listed: Vec<_> = listed.collect();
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
        let rules = LeftOut::new(folder.path(), &["out/".to_string()]);
        let out = folder.path().join("docs/out");
        assert!(rules.has(&out, true) && !rules.has(&out, false));
    }

    #[test]
    fn an_open_file_is_searched_as_it_is_in_the_app() {
        let folder = folder(&[("a.txt", "old"), ("b.txt", "old")]);
        let path = folder.path().join("a.txt");
        let open = HashMap::from([(path.clone(), Rope::from("one\nnew"))]);
        let lines = |text| {
            let told = told(&query(text), folder.path(), &open);
            let files = told.into_iter().flat_map(|(files, _)| files);
            files
                .map(|it| (it.path, it.lines[0].line))
                .collect::<Vec<_>>()
        };
        assert_eq!(lines("new"), [(path, 2)]);
        assert_eq!(lines("old"), [(folder.path().join("b.txt"), 1)]);
    }
}
