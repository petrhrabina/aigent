//! Git over the files in memory: what was committed, what is staged, and by it the changes and their
//! patches. It behaves as the real one, so that the window can be tried over either.

use std::path::Path;

use domain::{
    BackendError, Change, ChangeKind, LineChange, LineCounts, Patch, PatchFile,
    Result, Staged,
};
use similar::TextDiff;

use crate::documents::{Documents, Key, State};

/// The text of a file, `None` when there is none.
type Text = Option<String>;

/// A file as git has it.
pub(crate) struct Tracked {
    key: Key,
    head: Text,
    /// What is staged, `None` when nothing is.
    index: Option<Text>,
}

impl State {
    /// Remembers what was committed of the file, unless it is known.
    pub(crate) fn track(&mut self, key: &Key, head: Text) {
        if !self.git.iter().any(|it| it.key == *key) {
            self.git.push(Tracked {
                key: key.clone(),
                head,
                index: None,
            });
        }
    }

    fn tracked(&mut self, cwd: &Path, path: &str) -> Result<&mut Tracked> {
        let mut all = self.git.iter_mut();
        all.find(|it| it.key.0 == cwd && it.key.1 == path)
            .ok_or_else(|| BackendError::not_found(format!("The change of {path}")))
    }
}

impl Tracked {
    fn change(&self, now: &Text) -> Option<Change> {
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

    fn patch(&self, now: &Text) -> String {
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
        let diff =
            TextDiff::from_lines(old.unwrap_or_default(), new.unwrap_or_default());
        let hunks = diff
            .unified_diff()
            .context_radius(usize::MAX / 4)
            .header(&name("a", &self.head), &name("b", now))
            .to_string();
        format!("diff --git a/{path} b/{path}\n{mode}{hunks}")
    }
}

fn line_changes(old: &Text, new: &Text) -> Vec<LineChange> {
    let (old, new) = (old.as_deref(), new.as_deref());
    let diff =
        TextDiff::from_lines(old.unwrap_or_default(), new.unwrap_or_default());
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

impl Documents {
    pub fn changes(&self, cwd: &Path) -> Vec<Change> {
        let state = self.state();
        let tracked = state.git.iter().filter(|it| it.key.0 == cwd);
        tracked
            .filter_map(|it| it.change(&state.now(&it.key)))
            .collect()
    }

    /// The texts that are open go before those of the disk.
    pub fn patch(&self, cwd: &Path, path: Option<&str>) -> Patch {
        let state = self.state();
        let mut patch = Patch::default();
        let tracked = state.git.iter().filter(|it| it.key.0 == cwd);
        for file in tracked.filter(|it| path.is_none_or(|path| path == it.key.1)) {
            let now = state.now(&file.key).map(|on_disk| {
                let open = state.open.get(&file.key);
                open.map_or(on_disk, |open| open.text.text.clone())
            });
            let text = file.patch(&now);
            if text.is_empty() {
                continue;
            }
            patch.text.push_str(&text);
            patch.files.push(PatchFile {
                name: file.key.1.clone(),
                path: file.key.1.clone(),
            });
        }
        patch
    }

    /// Nothing for a file that was not committed, it is all new.
    pub fn lines_against_head(&self, key: &Key, text: &str) -> Vec<LineChange> {
        let state = self.state();
        let file = state.git.iter().find(|it| it.key == *key);
        match file {
            Some(Tracked { head: Some(_), .. }) => {}
            _ => return Vec::new(),
        }
        let head = file.and_then(|it| it.head.clone());
        line_changes(&head, &Some(text.to_string()))
    }

    pub fn stage(
        &self,
        cwd: &Path,
        paths: &[String],
        is_staged: bool,
    ) -> Result<()> {
        let mut state = self.state();
        for path in paths {
            let now = state.now(&(cwd.to_path_buf(), path.clone()));
            let file = state.tracked(cwd, path)?;
            file.index = is_staged.then_some(now);
        }
        Ok(())
    }

    pub fn commit(&self, cwd: &Path) -> Result<()> {
        let mut state = self.state();
        let files = state.git.iter_mut().filter(|it| it.key.0 == cwd);
        let mut is_empty = true;
        for file in files {
            if let Some(index) = file.index.take() {
                file.head = index;
                is_empty = false;
            }
        }
        match is_empty {
            true => Err(BackendError::refused("Nothing is staged for the commit")),
            false => Ok(()),
        }
    }

    /// The caller tells the open documents of it.
    pub fn throw_away(&self, cwd: &Path, paths: &[String]) -> Result<()> {
        let mut state = self.state();
        for path in paths {
            let file = state.tracked(cwd, path)?;
            file.index = None;
            let head = file.head.clone();
            state.write(&(cwd.to_path_buf(), path.clone()), head);
        }
        Ok(())
    }
}
