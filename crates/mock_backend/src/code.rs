//! Made-up changes in git, terminals and diagnostics over the real texts of files.

use std::path::{Path, PathBuf};

use domain::{
    Change, ChangeKind, CodeDiagnostic, Diagnostic, FileDiagnostics, GitStatus,
    LineCounts, Severity, Terminal, TerminalColor, TerminalId, TerminalLine,
    Utf16Position, added_file_patch,
};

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

/// The git of one folder.
#[derive(Default)]
pub(crate) struct Repo {
    pub branch: String,
    pub changes: Vec<(Change, String)>,
}

impl Repo {
    pub fn status(&self) -> GitStatus {
        GitStatus {
            branch: Some(self.branch.clone()),
            changes: self.changes.iter().map(|(it, _)| it.clone()).collect(),
        }
    }
}

/// A changed file and its patch. The patch has the whole file as its context, the window folds the
/// unchanged parts itself.
pub fn modified(path: &str, text: &str, edits: &[Edit]) -> (Change, String) {
    let mut body = String::new();
    let (mut added, mut removed) = (0, 0);
    for (ix, line) in text.lines().enumerate() {
        let number = ix + 1;
        let mut is_added = false;
        for edit in edits {
            match edit {
                Edit::Removed { before, lines } if *before == number => {
                    for old in *lines {
                        body.push_str(&format!("-{old}\n"));
                    }
                    removed += lines.len();
                }
                Edit::Replaced { line, old } if *line == number => {
                    body.push_str(&format!("-{old}\n"));
                    removed += 1;
                    is_added = true;
                }
                Edit::Added { line, count }
                    if (*line..line + count).contains(&number) =>
                {
                    is_added = true;
                }
                _ => {}
            }
        }
        added += usize::from(is_added);
        let sign = if is_added { '+' } else { ' ' };
        body.push_str(&format!("{sign}{line}\n"));
    }

    let new_count = text.lines().count();
    let old_count = new_count + removed - added;
    let patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,{old_count} +1,{new_count} @@\n{body}"
    );
    let change = Change {
        path: path.to_string(),
        kind: ChangeKind::Modified,
        staged: Some(false),
        lines: Some(LineCounts { added, removed }),
    };
    (change, patch)
}

pub fn added(path: &str, text: &str) -> (Change, String) {
    let change = Change {
        path: path.to_string(),
        kind: ChangeKind::Added,
        staged: Some(false),
        lines: Some(LineCounts {
            added: text.lines().count(),
            removed: 0,
        }),
    };
    (change, added_file_patch(path, text))
}

pub fn deleted(path: &str, text: &str) -> (Change, String) {
    let count = text.lines().count();
    let mut patch = format!(
        "diff --git a/{path} b/{path}\ndeleted file mode 100644\n--- a/{path}\n+++ /dev/null\n@@ -1,{count} +0,0 @@\n"
    );
    for line in text.lines() {
        patch.push_str(&format!("-{line}\n"));
    }
    let change = Change {
        path: path.to_string(),
        kind: ChangeKind::Deleted,
        staged: Some(false),
        lines: Some(LineCounts {
            added: 0,
            removed: count,
        }),
    };
    (change, patch)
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

/// The prompt of the shell: the folder and the branch.
fn prompt(cwd: &Path, branch: &str) -> TerminalLine {
    let name = cwd.file_name().unwrap_or_default().to_string_lossy();
    let parent = cwd.parent().map(|it| it.display().to_string());
    let parent = parent.unwrap_or_default();
    let parent = match parent.split_once("/code") {
        Some((_, rest)) => format!("~/code{rest}/"),
        None => format!("{parent}/"),
    };
    TerminalLine::default()
        .with(TerminalColor::Muted, false, parent)
        .with(TerminalColor::Plain, true, name)
        .with(TerminalColor::Magenta, true, format!(" {branch}"))
}

pub fn new_terminal(
    id: TerminalId,
    cwd: &Path,
    branch: &str,
    task: Option<&str>,
) -> Terminal {
    let mut terminal = Terminal {
        id,
        title: task.map_or_else(|| "zsh".to_string(), |task| format!("task {task}")),
        cwd: cwd.to_path_buf(),
        lines: vec![prompt(cwd, branch)],
    };
    if let Some(task) = task {
        write(&mut terminal, branch, &format!("task {task}"), &[]);
    }
    terminal
}

/// Writes a command and its made-up output. Nothing is run.
pub fn write(
    terminal: &mut Terminal,
    branch: &str,
    command: &str,
    changes: &[Change],
) {
    let command = command.trim();
    let line = TerminalLine::default()
        .with(TerminalColor::Muted, false, "$ ")
        .with(TerminalColor::Plain, false, command);
    terminal.lines.push(line);

    let mut words = command.split_whitespace();
    let output: Vec<TerminalLine> = match (words.next(), words.next()) {
        (None, _) => Vec::new(),
        (Some("clear"), _) => {
            terminal.lines.clear();
            Vec::new()
        }
        (Some("git"), Some("status")) => git_status(branch, changes),
        (Some("task"), Some(task)) => vec![
            TerminalLine::default().with(TerminalColor::Green, false, format!("task: [{task}] …")),
            TerminalLine::default().with(
                TerminalColor::Muted,
                false,
                "simulated: the mock world runs no processes",
            ),
            TerminalLine::default().with(TerminalColor::Green, true, "✓ done in 0.0s"),
        ],
        (Some(program), _) => vec![TerminalLine::default().with(
            TerminalColor::Muted,
            false,
            format!("simulated: `{program}` was not run, the mock world runs no processes"),
        )],
    };
    terminal.lines.extend(output);
    terminal.lines.push(prompt(&terminal.cwd, branch));
}

fn git_status(branch: &str, changes: &[Change]) -> Vec<TerminalLine> {
    let mut lines = vec![TerminalLine::plain(format!("On branch {branch}"))];
    if changes.is_empty() {
        lines.push(TerminalLine::plain("nothing to commit, working tree clean"));
        return lines;
    }
    for change in changes {
        let (color, word) = match (change.is_staged(), change.kind) {
            (true, ChangeKind::Modified) => (TerminalColor::Green, "modified:   "),
            (true, ChangeKind::Added) => (TerminalColor::Green, "new file:   "),
            (true, ChangeKind::Deleted) => (TerminalColor::Green, "deleted:    "),
            (false, ChangeKind::Modified) => (TerminalColor::Red, "modified:   "),
            (false, ChangeKind::Added) => (TerminalColor::Red, "untracked:  "),
            (false, ChangeKind::Deleted) => (TerminalColor::Red, "deleted:    "),
        };
        let text = format!("        {word}{}", change.path);
        lines.push(TerminalLine::default().with(color, false, text));
    }
    lines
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
    fn patch_counts_what_was_added_and_removed() {
        let text = "one\ntwo\nthree\nfour\n";
        let edits = [
            Edit::Replaced { line: 2, old: "2" },
            Edit::Added { line: 3, count: 1 },
            Edit::Removed {
                before: 4,
                lines: &["gone", "too"],
            },
        ];
        let (change, patch) = modified("a.txt", text, &edits);
        assert_eq!(
            change.lines,
            Some(LineCounts {
                added: 2,
                removed: 3
            })
        );
        assert!(patch.contains(
            "@@ -1,5 +1,4 @@\n one\n-2\n+two\n+three\n-gone\n-too\n four\n"
        ));
    }

    #[test]
    fn written_command_ends_with_a_new_prompt() {
        let cwd = Path::new("/Users/me/code/ade/aigent");
        let mut terminal = new_terminal(TerminalId::new("t"), cwd, "main", None);
        assert_eq!(terminal.lines[0].text(), "~/code/ade/aigent main");
        write(&mut terminal, "main", "git status", &[]);
        let texts: Vec<_> = terminal.lines.iter().map(TerminalLine::text).collect();
        assert_eq!(texts[1], "$ git status");
        assert!(texts[3].contains("nothing to commit"));
        assert_eq!(texts.last().unwrap(), "~/code/ade/aigent main");
    }
}
