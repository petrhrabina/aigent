//! Made-up edits and diagnostics over the real texts of files.

use std::path::{Path, PathBuf};

use domain::{CodeDiagnostic, Diagnostic, FileDiagnostics, Severity, Utf16Position};

/// An edit by which the working copy differs from the last commit. The numbers of lines are from
/// one and are those of the present text of the file.
pub enum Edit {
    /// The line used to be `old`.
    Replaced { line: usize, old: &'static str },
    /// `count` lines from `line` on are new.
    Added { line: usize, count: usize },
    /// Before the line `before` there were the lines `lines`.
    Removed {
        before: usize,
        lines: &'static [&'static str],
    },
}

/// The text of the last commit, by that of now and the edits.
pub fn before(text: &str, edits: &[Edit]) -> String {
    let mut before = String::new();
    let mut put = |line: &str| {
        before.push_str(line);
        before.push('\n');
    };
    for (ix, line) in text.lines().enumerate() {
        let number = ix + 1;
        let mut is_kept = true;
        for edit in edits {
            match edit {
                Edit::Removed { before, lines } if *before == number => {
                    lines.iter().for_each(|line| put(line));
                }
                Edit::Replaced { line, old } if *line == number => {
                    put(old);
                    is_kept = false;
                }
                Edit::Added { line, count }
                    if (*line..line + count).contains(&number) =>
                {
                    is_kept = false;
                }
                _ => {}
            }
        }
        if is_kept {
            put(line);
        }
    }
    before
}

pub fn diagnostic(
    path: &str,
    (line, column, length): (usize, usize, usize),
    severity: Severity,
    message: &str,
) -> Diagnostic {
    Diagnostic {
        path: path.to_string(),
        line,
        column,
        length,
        severity,
        message: message.to_string(),
        source: "rust-analyzer (mock)".to_string(),
    }
}

/// The diagnostics of one file as a language server tells them.
pub(crate) fn of_file(
    cwd: &Path,
    path: &str,
    all: &[Diagnostic],
) -> FileDiagnostics {
    let small = |number: usize| u32::try_from(number).unwrap_or(u32::MAX);
    let items = all.iter().filter(|it| it.path == path).map(|it| {
        // The texts are in ASCII there, where a character is one unit.
        let line = small(it.line.saturating_sub(1));
        let column = small(it.column.saturating_sub(1));
        let end = column + small(it.length);
        CodeDiagnostic {
            range: Utf16Position { line, column }..Utf16Position {
                line,
                column: end,
            },
            severity: it.severity,
            code: None,
            source: Some(it.source.clone()),
            message: it.message.clone(),
            item: serde_json::Value::Null,
        }
    });
    FileDiagnostics {
        cwd: cwd.to_path_buf(),
        path: path.to_string(),
        server: 1,
        revision: None,
        items: items.collect(),
    }
}

/// The main folder `cwd` belongs to: the longest one it starts with.
pub(crate) fn main_folder<'a, T>(
    folders: &'a [(PathBuf, T)],
    cwd: &Path,
) -> Option<&'a (PathBuf, T)> {
    let inside = folders.iter().filter(|(main, _)| cwd.starts_with(main));
    inside.max_by_key(|(main, _)| main.as_os_str().len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_before_the_edits_is_known() {
        let edits = [
            Edit::Replaced { line: 2, old: "2" },
            Edit::Added { line: 3, count: 1 },
            Edit::Removed {
                before: 4,
                lines: &["gone", "too"],
            },
        ];
        let before = before("one\ntwo\nthree\nfour\n", &edits);
        assert_eq!(before, "one\n2\ngone\ntoo\nfour\n");
    }
}
