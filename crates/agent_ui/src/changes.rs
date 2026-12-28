//! What the edits of the agent have changed: the lines, and the text of a file before and after.
//!
//! The agent tells parts of the files, each with what was there and what is. The whole text
//! before an edit is made from the text there is now, by taking back that edit and all after it.

use std::{
    ops::Range,
    path::{Path, PathBuf},
};

use bridge::session::{ToolCall, ToolCallContent, ToolCallStatus};

/// A changed part of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    /// What was there; `None` when the file was written as a whole.
    pub old: Option<String>,
    /// What is there now.
    pub new: String,
    /// The line it starts at after the edit, from one, when the agent has told.
    pub line: Option<u32>,
}

/// How far an edit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditState {
    /// The file does not have it yet: the agent asks or works.
    Proposed,
    /// The file has it.
    Done,
    /// It was refused or has failed.
    Failed,
}

/// Changes of one file to be shown whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEdit {
    /// The file.
    pub path: PathBuf,
    /// In the order they were made.
    pub hunks: Vec<Hunk>,
    /// What the agent has changed there since.
    pub later: Vec<Hunk>,
    /// Whether the file has them.
    pub state: EditState,
}

impl FileEdit {
    /// The text of the file before and after the edit, when it is `now`. `None` when `now` does
    /// not have what the agent has told, because others have changed the file since.
    pub fn sides(&self, now: &str) -> Option<[String; 2]> {
        match self.state {
            EditState::Done => {
                let after = take_back(now, &self.later)?;
                let before = take_back(&after, &self.hunks)?;
                Some([before, after])
            }
            EditState::Proposed => {
                let mut after = now.to_string();
                for hunk in &self.hunks {
                    after = match &hunk.old {
                        None => hunk.new.clone(),
                        Some(old) => replace(&after, old, &hunk.new, None)?,
                    };
                }
                Some([now.to_string(), after])
            }
            EditState::Failed => None,
        }
    }

    /// The changed parts alone, before and after.
    pub fn parts(&self) -> [String; 2] {
        let join = |texts: Vec<&str>| texts.join("\n\n");
        let old = self.hunks.iter().filter_map(|hunk| hunk.old.as_deref());
        let new = self.hunks.iter().map(|hunk| hunk.new.as_str());
        [join(old.collect()), join(new.collect())]
    }
}

/// `now` as it was before `hunks`.
fn take_back(now: &str, hunks: &[Hunk]) -> Option<String> {
    let mut text = now.to_string();
    for hunk in hunks.iter().rev() {
        text = match &hunk.old {
            Some(old) => replace(&text, &hunk.new, old, hunk.line)?,
            None if text.trim_end() == hunk.new.trim_end() => String::new(),
            None => return None,
        };
    }
    Some(text)
}

/// `text` with `to` in place of `from`, which starts at `line` or is there once.
fn replace(text: &str, from: &str, to: &str, line: Option<u32>) -> Option<String> {
    let at_line = line.and_then(|line| {
        let start = start_of_line(text, line)?;
        let rest = &text[start..];
        if from.is_empty() {
            return Some(start..start);
        }
        let after = rest.strip_prefix(from)?;
        let is_whole = after.is_empty() || after.starts_with('\n');
        is_whole.then_some(start..start + from.len())
    });
    let found = at_line.or_else(|| {
        let mut places = text.match_indices(from);
        let (start, _) = places.next().filter(|_| !from.is_empty())?;
        places.next().is_none().then_some(start..start + from.len())
    })?;
    let Range { start, mut end } = found;
    let mut to = to.to_string();
    if line.is_some() {
        // These are whole lines, and none of them have no end either.
        if from.is_empty() && !to.is_empty() {
            to.push('\n');
        } else if to.is_empty() && text[end..].starts_with('\n') {
            end += 1;
        }
    }
    Some([&text[..start], &to, &text[end..]].concat())
}

fn start_of_line(text: &str, line: u32) -> Option<usize> {
    let before = line.checked_sub(1)? as usize;
    if before == 0 {
        return Some(0);
    }
    let (end, _) = text.match_indices('\n').nth(before - 1)?;
    Some(end + 1)
}

/// The changes a tool call makes, by file.
pub(crate) fn edits_of(call: &ToolCall) -> Vec<FileEdit> {
    let diffs = call.content.iter().filter_map(|content| match content {
        ToolCallContent::Diff(diff) => Some(diff),
        _ => None,
    });
    let diffs: Vec<_> = diffs.collect();
    // The agent names a line for each part, or only the file.
    let has_lines = call.locations.len() == diffs.len();
    let state = match call.status {
        ToolCallStatus::Completed => EditState::Done,
        ToolCallStatus::Failed => EditState::Failed,
        _ => EditState::Proposed,
    };
    let mut edits: Vec<FileEdit> = Vec::new();
    for (at, diff) in diffs.into_iter().enumerate() {
        let hunk = Hunk {
            old: diff.old_text.clone(),
            new: diff.new_text.clone(),
            line: call.locations.get(at).filter(|_| has_lines).and_then(
                |location| location.line.filter(|_| location.path == diff.path),
            ),
        };
        match edits.iter_mut().find(|edit| edit.path == diff.path) {
            Some(edit) => edit.hunks.push(hunk),
            None => edits.push(FileEdit {
                path: diff.path.clone(),
                hunks: vec![hunk],
                later: Vec::new(),
                state,
            }),
        }
    }
    edits
}

/// The parts `edits` have made of the file at `path`, in their order.
pub(crate) fn hunks_of<'a>(
    edits: impl Iterator<Item = &'a FileEdit>,
    path: &Path,
) -> Vec<Hunk> {
    edits
        .filter(|edit| edit.path == path && edit.state == EditState::Done)
        .flat_map(|edit| edit.hunks.iter().cloned())
        .collect()
}

/// What happened to a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineKind {
    Same,
    Removed,
    Added,
}

/// Neighbouring lines of a hunk to which the same happened: their indexes in the new text, and
/// in the old one for those that are removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Run {
    pub(crate) kind: LineKind,
    pub(crate) lines: Range<usize>,
}

/// More pairs of lines than this are not compared: all of the old are removed and all of the
/// new are added.
const MAX_PAIRS: usize = 1_000_000;

/// How `new` comes from `old`, line by line.
pub(crate) fn runs(old: &str, new: &str) -> Vec<Run> {
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    let alike = |(a, b): &(&&str, &&str)| a == b;
    let start = old.iter().zip(&new).take_while(alike).count();
    let (old, new) = (&old[start..], &new[start..]);
    let end = old.iter().rev().zip(new.iter().rev()).take_while(alike);
    let end = end.count();
    let (old, new) = (&old[..old.len() - end], &new[..new.len() - end]);

    let mut runs: Vec<Run> = Vec::new();
    let mut push = |kind, at: usize| match runs.last_mut() {
        Some(run) if run.kind == kind && run.lines.end == at => run.lines.end += 1,
        _ => runs.push(Run {
            kind,
            lines: at..at + 1,
        }),
    };
    (0..start).for_each(|at| push(LineKind::Same, at));
    let (rows, columns) = (old.len(), new.len());
    let compares = rows * columns <= MAX_PAIRS;
    // How many lines the rests from each pair of lines have in common.
    let width = columns + 1;
    let mut common = vec![0u32; if compares { (rows + 1) * width } else { 0 }];
    if compares {
        for a in (0..rows).rev() {
            for b in (0..columns).rev() {
                common[a * width + b] = if old[a] == new[b] {
                    common[(a + 1) * width + b + 1] + 1
                } else {
                    common[(a + 1) * width + b].max(common[a * width + b + 1])
                };
            }
        }
    }
    let (mut a, mut b) = (0, 0);
    while a < rows || b < columns {
        if compares && a < rows && b < columns && old[a] == new[b] {
            push(LineKind::Same, start + b);
            (a, b) = (a + 1, b + 1);
        } else if a < rows
            && (b == columns
                || !compares
                || common[(a + 1) * width + b] >= common[a * width + b + 1])
        {
            push(LineKind::Removed, start + a);
            a += 1;
        } else {
            push(LineKind::Added, start + b);
            b += 1;
        }
    }
    (0..end).for_each(|at| push(LineKind::Same, start + columns + at));
    runs
}

/// How many lines were added and removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) added: usize,
    pub(crate) removed: usize,
}

pub(crate) fn counts<'a>(hunks: impl IntoIterator<Item = &'a Hunk>) -> Counts {
    let mut counts = Counts::default();
    for hunk in hunks {
        for run in runs(hunk.old.as_deref().unwrap_or_default(), &hunk.new) {
            match run.kind {
                LineKind::Same => {}
                LineKind::Removed => counts.removed += run.lines.len(),
                LineKind::Added => counts.added += run.lines.len(),
            }
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{Counts, EditState, FileEdit, Hunk, LineKind, counts, runs};

    fn hunk(old: &str, new: &str, line: Option<u32>) -> Hunk {
        Hunk {
            old: Some(old.to_string()),
            new: new.to_string(),
            line,
        }
    }

    fn edit(hunks: Vec<Hunk>, later: Vec<Hunk>) -> FileEdit {
        FileEdit {
            path: PathBuf::from("a.rs"),
            hunks,
            later,
            state: EditState::Done,
        }
    }

    fn sides(edit: &FileEdit, now: &str) -> Option<(String, String)> {
        edit.sides(now).map(|[before, after]| (before, after))
    }

    fn both(before: &str, after: &str) -> Option<(String, String)> {
        Some((before.to_string(), after.to_string()))
    }

    #[test]
    fn the_text_before_an_edit_is_made_from_the_text_now() {
        let one = edit(vec![hunk("b", "B", Some(2))], vec![]);
        assert_eq!(
            sides(&one, "a\nB\nc\nB\n"),
            both("a\nb\nc\nB\n", "a\nB\nc\nB\n")
        );

        // Two parts of one edit, and an edit after them.
        let two = edit(
            vec![hunk("a", "a\na2", Some(1)), hunk("d", "D", Some(5))],
            vec![hunk("D", "E", Some(5))],
        );
        assert_eq!(
            sides(&two, "a\na2\nb\nc\nE"),
            both("a\nb\nc\nd", "a\na2\nb\nc\nD")
        );
        assert_eq!(sides(&two, "something else"), None);
    }

    #[test]
    fn a_part_without_a_line_has_to_be_there_once() {
        let edit = edit(vec![hunk("old", "new", None)], vec![]);
        assert_eq!(sides(&edit, "x new y"), both("x old y", "x new y"));
        assert_eq!(sides(&edit, "new new"), None);
        assert_eq!(sides(&edit, ""), None);
    }

    #[test]
    fn lines_that_came_or_went_whole_leave_no_empty_line() {
        let added = edit(vec![hunk("", "x\ny", Some(2))], vec![]);
        assert_eq!(sides(&added, "a\nx\ny\nb\n").unwrap().0, "a\nb\n");
        let removed = edit(vec![hunk("x\ny", "", Some(2))], vec![]);
        assert_eq!(sides(&removed, "a\nb\n").unwrap().0, "a\nx\ny\nb\n");
    }

    #[test]
    fn a_new_file_was_empty_and_a_proposed_edit_is_put_in() {
        let mut new = edit(
            vec![Hunk {
                old: None,
                new: "all\n".to_string(),
                line: None,
            }],
            vec![],
        );
        assert_eq!(sides(&new, "all\n"), both("", "all\n"));
        assert_eq!(sides(&new, "more\n"), None);
        new.state = EditState::Proposed;
        assert_eq!(sides(&new, "now"), both("now", "all\n"));
        let mut change = edit(vec![hunk("b", "c", None)], vec![]);
        change.state = EditState::Proposed;
        assert_eq!(sides(&change, "a b"), both("a b", "a c"));
        change.state = EditState::Failed;
        assert_eq!(sides(&change, "a b"), None);
        assert_eq!(change.parts(), ["b", "c"]);
    }

    #[test]
    fn lines_are_compared() {
        let shown = |old: &str, new: &str| {
            let shown = runs(old, new).into_iter().map(|run| {
                let (sign, text) = match run.kind {
                    LineKind::Same => (' ', new),
                    LineKind::Removed => ('-', old),
                    LineKind::Added => ('+', new),
                };
                let lines: Vec<_> = text.lines().collect();
                format!("{sign}{}", lines[run.lines].join(""))
            });
            shown.collect::<String>()
        };
        assert_eq!(shown("a\nb\nc\nd", "a\nx\nc\ny\nd"), " a-b+x c+y d");
        assert_eq!(shown("", "a\nb"), "+ab");
        assert_eq!(shown("a", "a"), " a");
        assert_eq!(shown("a\na\nb", "a\nb"), " a-a b");
    }

    #[test]
    fn a_great_change_is_counted_without_comparing_all() {
        let text = |name: &str| {
            let lines = (0..20_000).map(|line| format!("{name} {line}\n"));
            lines.collect::<String>()
        };
        let whole = hunk(&text("old"), &text("new"), None);
        let started = std::time::Instant::now();
        let (added, removed) = (20_000, 20_000);
        assert_eq!(counts([&whole]), Counts { added, removed });
        assert!(started.elapsed().as_secs() < 5);
    }
}
