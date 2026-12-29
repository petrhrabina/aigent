//! Made-up edits and diagnostics over the real texts of files.

use std::path::{Path, PathBuf};

use domain::{CodeDiagnostic, FileDiagnostics, Severity, Utf16Position};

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

/// What is wrong at a place of a file.
pub(crate) struct Mark {
    path: &'static str,
    /// The line and the column, from one, and how many characters are marked.
    place: (usize, usize, usize),
    severity: Severity,
    message: &'static str,
}

pub(crate) fn mark(
    path: &'static str,
    place: (usize, usize, usize),
    severity: Severity,
    message: &'static str,
) -> Mark {
    Mark {
        path,
        place,
        severity,
        message,
    }
}

/// The diagnostics of all the files as a language server tells them.
pub(crate) fn of_files(cwd: &Path, all: &[Mark]) -> Vec<FileDiagnostics> {
    let mut paths: Vec<_> = all.iter().map(|it| it.path).collect();
    paths.dedup();
    paths.into_iter().map(|it| of_file(cwd, it, all)).collect()
}

fn of_file(cwd: &Path, path: &str, all: &[Mark]) -> FileDiagnostics {
    let small = |number: usize| u32::try_from(number).unwrap_or(u32::MAX);
    let items = all.iter().filter(|it| it.path == path).map(|it| {
        // The texts are in ASCII there, where a character is one unit.
        let (line, column, length) = it.place;
        let line = small(line.saturating_sub(1));
        let column = small(column.saturating_sub(1));
        let end = column + small(length);
        CodeDiagnostic {
            range: Utf16Position { line, column }..Utf16Position {
                line,
                column: end,
            },
            severity: it.severity,
            code: None,
            source: Some("rust-analyzer (mock)".to_string()),
            message: it.message.to_string(),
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
