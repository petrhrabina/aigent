//! The work with code in one folder: search, tasks, terminals and diagnostics.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::TerminalId;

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
    /// The column of the first match, from one, and its length, both in characters.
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

/// The colour of a text in the terminal, the window converts it to a colour of the theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TerminalColor {
    #[default]
    Plain,
    Muted,
    Green,
    Blue,
    Yellow,
    Red,
    Magenta,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalSpan {
    pub color: TerminalColor,
    pub is_bold: bool,
    pub text: String,
}

/// A line of the terminal as pieces of the same look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerminalLine(pub Vec<TerminalSpan>);

impl TerminalLine {
    pub fn plain(text: impl Into<String>) -> Self {
        Self::default().with(TerminalColor::Plain, false, text)
    }

    pub fn with(
        mut self,
        color: TerminalColor,
        is_bold: bool,
        text: impl Into<String>,
    ) -> Self {
        self.0.push(TerminalSpan {
            color,
            is_bold,
            text: text.into(),
        });
        self
    }

    pub fn text(&self) -> String {
        self.0.iter().map(|span| span.text.as_str()).collect()
    }
}

/// A terminal and what is seen in it. The last line is the prompt the user types after.
#[derive(Clone, Debug, PartialEq)]
pub struct Terminal {
    pub id: TerminalId,
    pub title: String,
    pub cwd: PathBuf,
    pub lines: Vec<TerminalLine>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Info,
    Hint,
}

/// An error or a warning in the code, as a language server reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    /// The path from `cwd`.
    pub path: String,
    /// The number of the line and of the column, from one.
    pub line: usize,
    pub column: usize,
    /// How many characters are marked.
    pub length: usize,
    pub severity: Severity,
    pub message: String,
    pub source: String,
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
    fn tasks_with_a_description_are_read_from_the_taskfile() {
        let text = "version: '3'\n\ntasks:\n  default:\n    cmd: task --list\n\n  build:\n    desc: Check and compile\n    cmds:\n      - cargo build\n\n  'logs:*':\n    desc: \"Follow the logs\"\n\n  fmt: cargo fmt\n";
        let tasks = parse_taskfile(text);
        let names: Vec<_> = tasks.iter().map(|it| it.name.as_str()).collect();
        assert_eq!(names, ["build", "logs:*"]);
        assert_eq!(tasks[1].description, "Follow the logs");
    }
}
