//! Made-up edits, terminals and diagnostics over the real texts of files.

use std::path::{Path, PathBuf};

use domain::{
    Change, ChangeKind, CodeDiagnostic, Diagnostic, FileDiagnostics, Severity,
    Terminal, TerminalColor, TerminalId, TerminalLine, Utf16Position,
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
        let color = match change.is_staged() {
            true => TerminalColor::Green,
            false => TerminalColor::Red,
        };
        let word = match change.kind {
            ChangeKind::Modified => "modified:   ",
            ChangeKind::Added if change.is_staged() => "new file:   ",
            ChangeKind::Added => "untracked:  ",
            ChangeKind::Deleted => "deleted:    ",
            ChangeKind::Renamed => "renamed:    ",
            ChangeKind::Conflicted => "both modified:   ",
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
