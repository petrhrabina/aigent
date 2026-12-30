//! The work with code in one folder: search, tasks and diagnostics.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

/// What is searched for in the contents of files.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchQuery {
    pub text: String,
    pub is_case_sensitive: bool,
    pub is_whole_word: bool,
    /// The text is a regular expression.
    pub is_regex: bool,
}

/// The number of one search. A later search has a greater one, in the whole application.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchId(u64);

impl SearchId {
    #[allow(clippy::new_without_default, reason = "each one is another")]
    pub fn new() -> Self {
        static LAST: AtomicU64 = AtomicU64::new(0);
        Self(LAST.fetch_add(1, Ordering::Relaxed) + 1)
    }

    #[must_use]
    pub fn number(self) -> u64 {
        self.0
    }
}

impl From<u64> for SearchId {
    fn from(number: u64) -> Self {
        Self(number)
    }
}

/// Why a search has ended by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchEnd {
    /// All files were searched.
    All,
    /// There are more matches than a search tells of.
    Limit,
    /// The regular expression is wrong, and why.
    BadPattern(String),
}

/// A file and the lines the text was found on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMatches {
    /// The path from `cwd`.
    pub path: String,
    pub lines: Vec<LineMatch>,
}

/// A line with all its matches. A long line comes as its parts around them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineMatch {
    /// The number of the line, from one.
    pub line: usize,
    /// How many characters of the line are before `text`.
    pub cut: usize,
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

/// A task of `Taskfile.yml`.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskInfo {
    pub name: String,
    pub description: String,
}

/// The tasks with a description, as `task --list` prints them. It reads one file only and does not
/// open the included ones (`includes`).
#[must_use]
pub fn parse_taskfile(text: &str) -> Vec<TaskInfo> {
    let mut tasks: Vec<TaskInfo> = Vec::new();
    let mut name: Option<String> = None;
    let lines = text.lines().skip_while(|line| line.trim_end() != "tasks:");
    for line in lines.skip(1) {
        let indent = line.len() - line.trim_start().len();
        let content = line.trim();
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        match indent {
            // Another section on the level of `tasks:`.
            0 => break,
            2 => {
                let key = content.split(':').next().unwrap_or_default();
                // A name with a colon is in quotes: 'logs:*'.
                let quoted = content.strip_prefix(['\'', '"']);
                let quoted = quoted.and_then(|rest| rest.split(['\'', '"']).next());
                name = Some(quoted.unwrap_or(key).to_string());
            }
            4 => {
                if let (Some(task), Some(desc)) =
                    (&name, content.strip_prefix("desc:"))
                {
                    tasks.push(TaskInfo {
                        name: task.clone(),
                        description: desc
                            .trim()
                            .trim_matches(['\'', '"'])
                            .to_string(),
                    });
                }
            }
            _ => {}
        }
    }
    tasks
}

/// The worst is the first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
    Hint,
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

    #[test]
    fn of_a_long_line_only_what_is_around_the_match_is_kept() {
        let short = LineMatch::around(3, "let a = b;", 4..5);
        assert_eq!((short.text.as_str(), short.first()), ("let a = b;", (5, 1)));
        let long = format!("{}name{}", "é".repeat(500), "x".repeat(500));
        let found = LineMatch::around(1, &long, 1000..1004);
        assert_eq!(found.first(), (501, 4));
        assert_eq!(&found.text[found.ranges[0].clone()], "name");
        assert!(found.text.len() <= LineMatch::KEPT);
    }

    #[test]
    fn tasks_with_a_description_are_read_from_the_taskfile() {
        let text = "version: '3'\n\ntasks:\n  default:\n    cmd: task --list\n\n  build:\n    desc: Check and compile\n    cmds:\n      - cargo build\n\n  'logs:*':\n    desc: \"Follow the logs\"\n\n  fmt: cargo fmt\n";
        let tasks = parse_taskfile(text);
        let names: Vec<_> = tasks.iter().map(|it| it.name.as_str()).collect();
        assert_eq!(names, ["build", "logs:*"]);
        assert_eq!(tasks[1].description, "Follow the logs");
    }
}
