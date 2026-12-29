//! The work with code in one folder: search, changes in git, tasks, terminals and diagnostics.

use std::ops::Range;
use std::path::PathBuf;

use crate::TerminalId;

/// What is searched for in the contents of files.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchQuery {
    pub text: String,
    pub is_case_sensitive: bool,
    pub is_whole_word: bool,
}

/// A file and the lines the text was found on.
#[derive(Clone, Debug, PartialEq)]
pub struct FileMatches {
    /// The path from `cwd`.
    pub path: String,
    pub lines: Vec<LineMatch>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LineMatch {
    /// The number of the line, from one.
    pub line: usize,
    pub text: String,
    /// Where in `text` the matches are, in bytes.
    pub ranges: Vec<Range<usize>>,
}

/// Finds `query` in the text of one file. Without `is_case_sensitive` the case is ignored for ASCII
/// only, so the lengths in bytes stay the same.
pub fn find_in_text(text: &str, query: &SearchQuery) -> Vec<LineMatch> {
    let fold = |text: &str| match query.is_case_sensitive {
        true => text.to_string(),
        false => text.to_ascii_lowercase(),
    };
    let needle = fold(&query.text);
    if needle.is_empty() {
        return Vec::new();
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';

    let lines = text.lines().enumerate();
    let found = lines.filter_map(|(ix, line)| {
        let folded = fold(line);
        let ranges: Vec<_> = folded
            .match_indices(&needle)
            .map(|(start, found)| start..start + found.len())
            .filter(|range| {
                let before = line[..range.start].chars().next_back();
                let after = line[range.end..].chars().next();
                !query.is_whole_word
                    || (!before.is_some_and(is_word) && !after.is_some_and(is_word))
            })
            .collect();
        (!ranges.is_empty()).then(|| LineMatch {
            line: ix + 1,
            text: line.to_string(),
            ranges,
        })
    });
    found.collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Modified,
    Added,
    Deleted,
}

/// How many lines a change adds and removes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineCounts {
    pub added: usize,
    pub removed: usize,
}

/// A file that differs from the last commit. What the backend does not know is `None`: it need not
/// offer [`crate::Feature::Changes`].
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// The path from `cwd`.
    pub path: String,
    pub kind: ChangeKind,
    /// Whether it goes into the next commit.
    pub staged: Option<bool>,
    pub lines: Option<LineCounts>,
}

impl Change {
    pub fn is_staged(&self) -> bool {
        self.staged == Some(true)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GitStatus {
    /// `None` in a folder that is in no repository.
    pub branch: Option<String>,
    pub changes: Vec<Change>,
}

/// The patch of a new file, in which all lines are added.
pub fn added_file_patch(path: &str, text: &str) -> String {
    let count = text.lines().count();
    let mut patch = format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{count} @@\n"
    );
    for line in text.lines() {
        patch.push_str(&format!("+{line}\n"));
    }
    patch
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

    fn query(text: &str) -> SearchQuery {
        SearchQuery {
            text: text.into(),
            ..SearchQuery::default()
        }
    }

    // A list with one range is meant here, it is no mistake for `collect`.
    #[allow(clippy::single_range_in_vec_init)]
    #[test]
    fn text_is_found_by_case_and_by_whole_words() {
        let text = "let total = Total::new();\nsubtotal\n";
        let lines = |query: &SearchQuery| -> Vec<_> {
            let found = find_in_text(text, query);
            found.into_iter().map(|it| (it.line, it.ranges)).collect()
        };
        assert_eq!(
            lines(&query("total")),
            [(1, vec![4..9, 12..17]), (2, vec![3..8])]
        );
        let exact = SearchQuery {
            is_case_sensitive: true,
            ..query("Total")
        };
        assert_eq!(lines(&exact), [(1, vec![12..17])]);
        let word = SearchQuery {
            is_whole_word: true,
            ..query("total")
        };
        assert_eq!(lines(&word), [(1, vec![4..9, 12..17])]);
        assert!(find_in_text(text, &query("")).is_empty());
    }

    #[test]
    fn tasks_with_a_description_are_read_from_the_taskfile() {
        let text = "version: '3'\n\ntasks:\n  default:\n    cmd: task --list\n\n  build:\n    desc: Check and compile\n    cmds:\n      - cargo build\n\n  'logs:*':\n    desc: \"Follow the logs\"\n\n  fmt: cargo fmt\n";
        let tasks = parse_taskfile(text);
        let names: Vec<_> = tasks.iter().map(|it| it.name.as_str()).collect();
        assert_eq!(names, ["build", "logs:*"]);
        assert_eq!(tasks[1].description, "Follow the logs");
    }

    #[test]
    fn new_file_is_a_patch_of_added_lines() {
        let patch = added_file_patch("a/b.md", "one\ntwo\n");
        assert!(patch.contains("@@ -0,0 +1,2 @@\n+one\n+two\n"));
    }
}
