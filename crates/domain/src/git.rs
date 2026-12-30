//! What git says of one folder: the branch, the changed files and what their texts have against the
//! last commit.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    /// A merge has left it to the user.
    Conflicted,
}

/// How much of a change the next commit takes. It is git's own index, so it says also what was staged
/// in a terminal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Staged {
    #[default]
    No,
    /// The file was changed again since, or only some of its lines were staged.
    Partly,
    Yes,
}

/// How many lines a change adds and removes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineCounts {
    pub added: usize,
    pub removed: usize,
}

/// A file that differs from the last commit.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// The path from `cwd`.
    pub path: String,
    /// The path in the last commit, of a renamed file.
    pub old_path: Option<String>,
    pub kind: ChangeKind,
    pub staged: Staged,
    /// `None` for a file that is binary or large, and where too many files are changed.
    pub lines: Option<LineCounts>,
}

impl Change {
    /// Whether the next commit takes something of it.
    #[must_use]
    pub fn is_staged(&self) -> bool {
        self.staged != Staged::No
    }

    /// The paths that [`crate::Backend::set_staged`] and [`crate::Backend::throw_away`] need for it.
    pub fn paths(&self) -> impl Iterator<Item = String> {
        [Some(&self.path), self.old_path.as_ref()]
            .into_iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
    }
}

/// What git was told to do and has not finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GitStatus {
    /// `None` in a folder that is in no repository. The id of the commit when it is on no branch.
    pub branch: Option<String>,
    /// It is on no branch, so nothing but itself would lead to a new commit.
    pub is_detached: bool,
    pub operation: Option<Operation>,
    pub changes: Vec<Change>,
}

/// What files have against the last commit, as `git diff` writes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Patch {
    pub text: String,
    /// The files in `text`, in its order.
    pub files: Vec<PatchFile>,
    /// The changed files that are not in `text`.
    pub left_out: Vec<LeftOut>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PatchFile {
    /// What the patch calls it: its path in the repository.
    pub name: String,
    /// The path from `cwd`.
    pub path: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LeftOut {
    /// The path from `cwd`.
    pub path: String,
    /// Why, as the end of a sentence about the file.
    pub reason: String,
}

/// Lines of an open file that the last commit does not have so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineChange {
    /// The first of them, from zero. When there are none, the removed ones were before this line.
    pub start: usize,
    pub count: usize,
    /// How many lines of the commit were in their place.
    pub removed: usize,
}
