//! What git says of one folder: the branch, the changed files and what their texts have against the
//! last commit.

/// How a file differs from the last commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// It has another text.
    Modified,
    /// It is not in the last commit.
    Added,
    /// It is only in the last commit.
    Deleted,
    /// It was at another path.
    Renamed,
    /// A merge has left it to the user.
    Conflicted,
}

/// How much of a change the next commit takes. It is git's own index, so it says also what was staged
/// in a terminal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Staged {
    /// Nothing of it.
    #[default]
    No,
    /// The file was changed again since, or only some of its lines were staged.
    Partly,
    /// All of it.
    Yes,
}

/// How many lines a change adds and removes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineCounts {
    /// Those that only the file has.
    pub added: usize,
    /// Those that only the commit has.
    pub removed: usize,
}

/// A file that differs from the last commit.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// The path from `cwd`.
    pub path: String,
    /// The path in the last commit, of a renamed file.
    pub old_path: Option<String>,
    /// How it differs.
    pub kind: ChangeKind,
    /// Whether the next commit takes it.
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

    /// The paths that [`crate::Repositories::set_staged`] and [`crate::Repositories::throw_away`] need for
    /// it.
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
    /// Two branches into one.
    Merge,
    /// Commits onto another one.
    Rebase,
    /// One commit of another branch.
    CherryPick,
    /// The opposite of a commit.
    Revert,
}

/// The state of git in a folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// `None` in a folder that is in no repository. The id of the commit when it is on no branch.
    pub branch: Option<String>,
    /// It is on no branch, so nothing but itself would lead to a new commit.
    pub is_detached: bool,
    /// What waits for its end.
    pub operation: Option<Operation>,
    /// The changed files.
    pub changes: Vec<Change>,
}

/// What files have against the last commit, as `git diff` writes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Patch {
    /// The sections of the files, one after another.
    pub text: String,
    /// The files in `text`, in its order.
    pub files: Vec<PatchFile>,
    /// The changed files that are not in `text`.
    pub left_out: Vec<LeftOut>,
}

/// A file of a patch.
#[derive(Clone, Debug, PartialEq)]
pub struct PatchFile {
    /// What the patch calls it: its path in the repository.
    pub name: String,
    /// The path from `cwd`.
    pub path: String,
}

/// A changed file that is not in a patch.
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
    /// How many of them there are.
    pub count: usize,
    /// How many lines of the commit were in their place.
    pub removed: usize,
}

impl Status {
    /// The branch, or that the folder has none.
    #[must_use]
    pub fn branch_name(&self) -> &str {
        self.branch.as_deref().unwrap_or("No repository")
    }
}
