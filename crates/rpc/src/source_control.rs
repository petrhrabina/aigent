use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct DiffInfo {
    /// The name of the branch, or of what HEAD is on.
    pub head: String,
    /// HEAD is on no branch, so nothing but itself would lead to a new commit.
    pub is_detached: bool,
    /// What git was told to do and has not finished.
    pub operation: Option<Operation>,
    pub branches: Vec<String>,
    pub tags: Vec<String>,
    pub diffs: Vec<FileDiff>,
    /// What else is known of each of `diffs`, in the same order.
    pub states: Vec<ChangeState>,
    /// How many lines the uncommitted changes add and remove.
    #[serde(default)]
    pub lines: LineCounts,
}

/// The lines of the changes since the last commit, the files that git does not know included.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct LineCounts {
    pub added: usize,
    pub removed: usize,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Operation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

/// How much of a change the next commit takes: what is in git's index.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum Staged {
    #[default]
    No,
    /// The file was changed again since, or only some of its lines were staged.
    Partly,
    Yes,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ChangeState {
    pub staged: Staged,
    /// `None` for a file that is binary or large, and where too many files are changed.
    pub lines: Option<LineCounts>,
}

/// What a file has against the last commit, as `git diff` writes it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Patch {
    pub text: String,
    /// The files in `text`, in its order.
    pub files: Vec<PatchFile>,
    /// The changed files that are not in `text`, and why.
    pub left_out: Vec<LeftOut>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PatchFile {
    /// What the patch calls it: its path in the repository.
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeftOut {
    pub path: PathBuf,
    pub reason: String,
}

/// Lines of a text that the last commit does not have so.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct LineChange {
    /// The first of them, from zero. When there are none, the removed ones were before this line.
    pub start: usize,
    pub count: usize,
    /// How many lines of the commit were in their place.
    pub removed: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum FileDiff {
    Modified(PathBuf),
    Added(PathBuf),
    Deleted(PathBuf),
    /// `edited` where the text is another than the old file's too.
    Renamed {
        old: PathBuf,
        new: PathBuf,
        edited: bool,
    },
    /// A merge has left it to the user.
    Conflicted(PathBuf),
}

impl FileDiff {
    #[must_use]
    pub fn path(&self) -> &PathBuf {
        match &self {
            FileDiff::Modified(p)
            | FileDiff::Added(p)
            | FileDiff::Deleted(p)
            | FileDiff::Conflicted(p)
            | FileDiff::Renamed { new: p, .. } => p,
        }
    }

    #[must_use]
    pub fn kind(&self) -> FileDiffKind {
        match self {
            FileDiff::Modified(_) => FileDiffKind::Modified,
            FileDiff::Added(_) => FileDiffKind::Added,
            FileDiff::Deleted(_) => FileDiffKind::Deleted,
            FileDiff::Renamed { .. } => FileDiffKind::Renamed,
            FileDiff::Conflicted(_) => FileDiffKind::Conflicted,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileDiffKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Conflicted,
}
