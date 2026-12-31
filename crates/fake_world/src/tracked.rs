//! Git over the files in memory: what was committed, what is staged, and by it the changes and their
//! patches. It behaves as the real one, so that the window can be tried over either.

use std::path::PathBuf;

use git::{Change, ChangeKind, LineChange, LineCounts, Staged};
use similar::TextDiff;

/// The folder and the path from it.
pub(crate) type Key = (PathBuf, String);

/// The text of a file, `None` when there is none.
pub(crate) type Text = Option<String>;

/// A file as git has it.
pub(crate) struct Tracked {
    pub(crate) key: Key,
    pub(crate) head: Text,
    /// What is staged, `None` when nothing is.
    pub(crate) index: Option<Text>,
}

impl Tracked {
    pub(crate) fn change(&self, now: &Text) -> Option<Change> {
        let staged = match &self.index {
            Some(index) if index == now => Staged::Yes,
            Some(_) => Staged::Partly,
            None => Staged::No,
        };
        let kind = match (&self.head, now) {
            _ if self.head == *now && staged == Staged::No => return None,
            (None, _) => ChangeKind::Added,
            (Some(_), None) => ChangeKind::Deleted,
            (Some(_), Some(_)) => ChangeKind::Modified,
        };
        let mut lines = LineCounts::default();
        for change in line_changes(&self.head, now) {
            lines.added += change.count;
            lines.removed += change.removed;
        }
        Some(Change {
            path: self.key.1.clone(),
            old_path: None,
            kind,
            staged,
            lines: Some(lines),
        })
    }

    pub(crate) fn patch(&self, now: &Text) -> String {
        if self.head == *now {
            return String::new();
        }
        let path = &self.key.1;
        let name = |side: &str, text: &Text| match text {
            Some(_) => format!("{side}/{path}"),
            None => "/dev/null".to_string(),
        };
        let mode = match (&self.head, now) {
            (None, _) => "new file mode 100644\n",
            (_, None) => "deleted file mode 100644\n",
            _ => "",
        };
        let (old, new) = (self.head.as_deref(), now.as_deref());
        let old = lines(old.unwrap_or_default());
        let new = lines(new.unwrap_or_default());
        let diff = compared(&old, &new);
        let hunks = diff
            .unified_diff()
            .context_radius(usize::MAX / 4)
            .header(&name("a", &self.head), &name("b", now))
            .to_string();
        format!("diff --git a/{path} b/{path}\n{mode}{hunks}")
    }
}

/// The lines as git has them. `TextDiff::from_lines` would end one by a lone `\r` too.
fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

fn compared<'a>(
    old: &'a [&'a str],
    new: &'a [&'a str],
) -> TextDiff<'a, 'a, 'a, str> {
    TextDiff::configure()
        .newline_terminated(true)
        .diff_slices(old, new)
}

pub(crate) fn line_changes(old: &Text, new: &Text) -> Vec<LineChange> {
    let (old, new) = (old.as_deref(), new.as_deref());
    let old = lines(old.unwrap_or_default());
    let new = lines(new.unwrap_or_default());
    let diff = compared(&old, &new);
    let changes = diff.ops().iter().filter(|op| {
        // An unchanged part has both sides too.
        op.tag() != similar::DiffTag::Equal
    });
    changes
        .map(|op| LineChange {
            start: op.new_range().start,
            count: op.new_range().len(),
            removed: op.old_range().len(),
        })
        .collect()
}
