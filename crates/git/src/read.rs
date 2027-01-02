//! What git says of the files in a folder, read by libgit2: the branch, the changed files and what of them
//! is staged. The program `git` makes the changes, see `write`.

use std::{
    collections::{BTreeMap, HashMap},
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use git2::{
    Delta, Diff, DiffDelta, DiffFindOptions, DiffOptions, Repository,
    RepositoryState, Tree,
};

use crate::repository::WorkspaceRepository;
use crate::{ChangeKind, Error, LineCounts, Operation, Staged};

/// What git says of a folder, with the full paths of the files.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct State {
    /// The name of the branch, or of what HEAD is on. `None` in a folder that is in no repository.
    pub branch: Option<String>,
    /// HEAD is on no branch, so nothing but itself would lead to a new commit.
    pub is_detached: bool,
    /// What git was told to do and has not finished.
    pub operation: Option<Operation>,
    /// The changed files in the order of their paths.
    pub files: Vec<ChangedFile>,
}

/// A file that differs from the last commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChangedFile {
    pub path: PathBuf,
    /// Where a renamed one was.
    pub old_path: Option<PathBuf>,
    pub kind: ChangeKind,
    pub staged: Staged,
    /// `None` for a file that is binary or large, and where too many files are changed.
    pub lines: Option<LineCounts>,
}

impl ChangedFile {
    /// One of which no more is known.
    pub fn new(path: impl Into<PathBuf>, kind: ChangeKind) -> Self {
        Self {
            path: path.into(),
            old_path: None,
            kind,
            staged: Staged::No,
            lines: None,
        }
    }
}

/// What git says of the folder now. It writes nothing, so a watch hears nothing of it.
pub(crate) fn state(cwd: &Path) -> Result<State, Error> {
    let what = format!("The changes in {} are not known", cwd.display());
    // Of a folder that is gone git says only that it is in no repository.
    match fs::read_dir(cwd) {
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(Error::NoFolder(cwd.to_path_buf()));
        }
        Err(error) => return Err(Error::failed(what, error)),
    }
    let Some(files) = WorkspaceRepository::find(cwd)? else {
        return Ok(State::default());
    };
    state_of(&files, cwd).map_err(|error| Error::of(&what, &error))
}

/// What `result` has, or `None` with its error logged. That git has no commit or no such object is how a
/// new repository is: DEBUG. Any other error leaves a part of git's state out: WARN.
fn git_or_log<T>(
    what: &str,
    workspace: &Path,
    result: Result<T, git2::Error>,
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            use git2::ErrorCode::{NotFound, UnbornBranch};
            if matches!(error.code(), NotFound | UnbornBranch) {
                tracing::debug!("git in {workspace:?}: could not {what}: {error:#}");
            } else {
                tracing::warn!("git in {workspace:?}: could not {what}: {error:#}");
            }
            None
        }
    }
}

/// The branch, or the first signs of the commit when HEAD is on none.
fn name_of_head(
    repo: &Repository,
    workspace: &Path,
    is_detached: bool,
) -> Result<String> {
    match repo.head() {
        // The name of a HEAD without a branch would be only `HEAD`.
        Ok(head) if is_detached => {
            Ok(head.target().map_or_else(String::new, |id| {
                id.to_string().chars().take(SHORT_ID).collect()
            }))
        }
        Ok(head) => {
            let name = head.shorthand().context("The name of the branch")?;
            Ok(name.to_string())
        }
        // A repository without a commit, or with a HEAD that names nothing, has no branch.
        Err(error) => {
            tracing::debug!("git in {workspace:?} has no branch: {error:#}");
            Ok("(No branch)".to_owned())
        }
    }
}

/// More pairs of a deleted and a new file are not looked through for the same text. It takes a tenth of a second
/// and is done after every save.
const SAME_AT_MOST: usize = 5_000 * 5_000;

/// More pairs are not compared by what their texts have in common.
const COMPARED_AT_MOST: usize = 200 * 200;

/// How a path of the repository differs between the last commit and the index, and between the index and the
/// folder.
#[derive(Debug, Default)]
struct Found {
    staged: Option<ChangeKind>,
    unstaged: Option<ChangeKind>,
    /// Where it was in the last commit, when the index has it under another path.
    renamed: Option<Rename>,
}

#[derive(Debug)]
struct Rename {
    old: PathBuf,
    /// The index has another text of it than the last commit.
    is_edited: bool,
}

impl Found {
    /// The one change from the last commit to the folder.
    fn kind(&self) -> ChangeKind {
        use ChangeKind::{Added, Conflicted, Deleted, Modified, Renamed};
        match (self.staged, self.unstaged) {
            (_, Some(Conflicted)) => Conflicted,
            (Some(kind @ (Added | Renamed)), _)
            | (Some(kind), None)
            | (None, Some(kind)) => kind,
            (Some(Modified), Some(Deleted)) => Deleted,
            // One that is deleted in the index can be in the folder still.
            _ => Modified,
        }
    }

    fn staged(&self) -> Staged {
        match (self.staged, self.unstaged) {
            (None, _) | (_, Some(ChangeKind::Conflicted)) => Staged::No,
            (Some(_), None) => Staged::Yes,
            (Some(_), Some(_)) => Staged::Partly,
        }
    }

    /// Whether it was renamed and has another text too.
    fn is_renamed_and_edited(&self) -> bool {
        let renamed = self.renamed.as_ref();
        renamed.is_some_and(|it| it.is_edited || self.unstaged.is_some())
    }
}

/// The changed files by their paths in the repository.
fn changed_files(
    repo: &Repository,
    head: Option<&Tree>,
    cwd: &Path,
) -> Result<BTreeMap<PathBuf, Found>> {
    let mut files: BTreeMap<PathBuf, Found> = BTreeMap::new();
    let mut options = DiffOptions::new();
    options
        .include_typechange(true)
        .include_untracked(true)
        .recurse_untracked_dirs(true);

    let unstaged = repo
        .diff_index_to_workdir(None, Some(&mut options))
        .context("The files cannot be compared with the index")?;
    for delta in unstaged.deltas() {
        if let (Some(path), Some(kind)) = (path_of(&delta), kind_of(delta.status()))
        {
            files.entry(path.to_path_buf()).or_default().unstaged = Some(kind);
        }
    }

    let staged = git_or_log(
        "compare the index with HEAD, what is staged is not shown",
        cwd,
        repo.diff_tree_to_index(head, None, Some(&mut options)),
    );
    let Some(mut staged) = staged else {
        return Ok(files);
    };
    find_renames(&mut staged, cwd);
    for delta in staged.deltas() {
        let (Some(path), Some(kind)) = (path_of(&delta), kind_of(delta.status()))
        else {
            continue;
        };
        // The comparison with the folder has told of a conflict.
        if kind == ChangeKind::Conflicted {
            continue;
        }
        let file = files.entry(path.to_path_buf()).or_default();
        file.staged = Some(kind);
        let old = delta.old_file();
        let (ChangeKind::Renamed, Some(old_path)) = (kind, old.path()) else {
            continue;
        };
        if file.unstaged == Some(ChangeKind::Deleted) {
            // It is gone from its new path since, so it was renamed to nothing.
            file.staged = Some(ChangeKind::Added);
            files.entry(old_path.to_path_buf()).or_default().staged =
                Some(ChangeKind::Deleted);
        } else {
            file.renamed = Some(Rename {
                old: old_path.to_path_buf(),
                is_edited: old.id() != delta.new_file().id(),
            });
        }
    }
    Ok(files)
}

/// Makes one change of a deleted and a new file that have the same text or most of it. Only of those in the
/// index, as `git status` does it. Where it cannot be done they stay two.
fn find_renames(staged: &mut Diff, cwd: &Path) {
    for (is_exact, most) in [(true, SAME_AT_MOST), (false, COMPARED_AT_MOST)] {
        let count = |kind| staged.deltas().filter(|it| it.status() == kind).count();
        let (deleted, added) = (count(Delta::Deleted), count(Delta::Added));
        let pairs = deleted * added;
        if pairs == 0 || pairs > most {
            continue;
        }
        let mut options = DiffFindOptions::new();
        // Without the limit libgit2 looks only at the first thousand for each new file.
        options
            .renames(true)
            .rename_limit(deleted)
            .exact_match_only(is_exact);
        // It fails where git lacks an old text, as in a partial clone.
        git_or_log(
            "find the renamed files, they are shown as added and deleted",
            cwd,
            staged.find_similar(Some(&mut options)),
        );
    }
}

fn path_of<'a>(delta: &DiffDelta<'a>) -> Option<&'a Path> {
    delta.new_file().path().or_else(|| delta.old_file().path())
}

/// `None` for what is no change.
fn kind_of(delta: Delta) -> Option<ChangeKind> {
    match delta {
        Delta::Added | Delta::Untracked => Some(ChangeKind::Added),
        Delta::Deleted => Some(ChangeKind::Deleted),
        // A link in the place of a file, or the other way round, is another text of it.
        Delta::Modified | Delta::Typechange => Some(ChangeKind::Modified),
        Delta::Renamed => Some(ChangeKind::Renamed),
        Delta::Conflicted => Some(ChangeKind::Conflicted),
        Delta::Unmodified | Delta::Ignored | Delta::Copied | Delta::Unreadable => {
            None
        }
    }
}

fn state_of(files: &WorkspaceRepository, workspace_path: &Path) -> Result<State> {
    let repo = &files.repo;
    let is_detached = git_or_log(
        "look whether HEAD is on a branch",
        workspace_path,
        repo.head_detached(),
    )
    .unwrap_or_default();
    let branch = name_of_head(repo, workspace_path, is_detached)?;

    let head = git_or_log(
        "read the tree of HEAD",
        workspace_path,
        repo.head().and_then(|head| head.peel_to_tree()),
    );
    let found = changed_files(repo, head.as_ref(), workspace_path)?;

    let mut counts = HashMap::new();
    if (1..=COUNTED_FILES).contains(&found.len()) {
        // Texts are compared only when the list has a file that was renamed and edited.
        let exact_only = !found.values().any(Found::is_renamed_and_edited);
        let counted = changed_lines(files, head.as_ref(), exact_only);
        let what = "count the changed lines";
        counts = git_or_log(what, workspace_path, counted).unwrap_or_default();
    }
    let changed = found.into_iter().map(|(path, found)| {
        let path = files.path_of(&path);
        ChangedFile {
            kind: found.kind(),
            staged: found.staged(),
            lines: counts.get(&path).copied(),
            old_path: found.renamed.map(|it| files.path_of(&it.old)),
            path,
        }
    });
    let mut changed: Vec<_> = changed.collect();
    // In a part of the repository a path can begin in another way than that of git.
    changed.sort_by(|one, other| one.path.cmp(&other.path));
    Ok(State {
        branch: Some(branch),
        is_detached,
        operation: operation(repo.state()),
        files: changed,
    })
}

/// As much of the id of a commit as people read.
const SHORT_ID: usize = 7;

fn operation(state: RepositoryState) -> Option<Operation> {
    use RepositoryState::{
        ApplyMailbox, ApplyMailboxOrRebase, Bisect, CherryPick, CherryPickSequence,
        Clean, Merge, Rebase, RebaseInteractive, RebaseMerge, Revert,
        RevertSequence,
    };
    match state {
        Merge => Some(Operation::Merge),
        Rebase | RebaseInteractive | RebaseMerge => Some(Operation::Rebase),
        CherryPick | CherryPickSequence => Some(Operation::CherryPick),
        Revert | RevertSequence => Some(Operation::Revert),
        Clean | Bisect | ApplyMailbox | ApplyMailboxOrRebase => None,
    }
}

/// The lines of more changed files than this are not counted: it happens after every save.
const COUNTED_FILES: usize = 2000;

/// The lines a larger file has are not counted, as those of a binary one.
const COUNTED_SIZE: i64 = 4 * 1024 * 1024;

/// How many lines each file of the folder has more and less than in `head`, but for the binary ones
/// and the large ones. A file that was only moved has none.
fn changed_lines(
    files: &WorkspaceRepository,
    head: Option<&git2::Tree>,
    exact_only: bool,
) -> Result<HashMap<PathBuf, LineCounts>, git2::Error> {
    let mut options = DiffOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .show_untracked_content(true)
        .max_size(COUNTED_SIZE);
    let mut diff = files
        .repo
        .diff_tree_to_workdir_with_index(head, Some(&mut options))?;
    let mut moved = DiffFindOptions::new();
    moved
        .renames(true)
        .for_untracked(true)
        .exact_match_only(exact_only);
    diff.find_similar(Some(&mut moved))?;
    let mut counts = HashMap::new();
    for index in 0..diff.deltas().len() {
        // Without a patch it has no other text.
        let Some(patch) = git2::Patch::from_diff(&diff, index)? else {
            continue;
        };
        let delta = patch.delta();
        let file = delta.new_file().path().or(delta.old_file().path());
        let Some(file) = file.filter(|_| !delta.flags().is_binary()) else {
            continue;
        };
        let (_, added, removed) = patch.line_stats()?;
        counts.insert(files.path_of(file), LineCounts { added, removed });
    }
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tracing::{
        Event, Level,
        field::{Field, Visit},
    };
    use tracing_subscriber::{
        Layer,
        layer::{Context, SubscriberExt},
    };

    use super::*;

    /// Keeps the level and the message of each event.
    #[derive(Clone, Default)]
    struct Heard(Arc<Mutex<Vec<(Level, String)>>>);

    struct Message(String);

    impl Visit for Message {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                self.0 = format!("{value:?}");
            }
        }
    }

    impl<S: tracing::Subscriber> Layer<S> for Heard {
        fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
            let mut message = Message(String::new());
            event.record(&mut message);
            let level = *event.metadata().level();
            self.0.lock().unwrap().push((level, message.0));
        }
    }

    /// What `act` gives, and what it logs on this thread.
    fn logged<T>(act: impl FnOnce() -> T) -> (T, Vec<(Level, String)>) {
        let heard = Heard::default();
        let subscriber = tracing_subscriber::registry().with(heard.clone());
        let given = tracing::subscriber::with_default(subscriber, act);
        let logged = heard.0.lock().unwrap().clone();
        (given, logged)
    }

    #[test]
    fn a_folder_that_is_not_under_git_is_no_warning() {
        let folder = tempfile::tempdir().unwrap();
        let (read, logged) = logged(|| state(folder.path()).unwrap());
        assert_eq!(read, State::default());
        let loud = logged.iter().filter(|(level, _)| *level <= Level::WARN);
        assert_eq!(loud.count(), 0, "{logged:?}");
    }

    #[test]
    fn a_failure_of_git_is_a_warning_with_its_cause() {
        let folder = tempfile::tempdir().unwrap();
        let (given, logged) = logged(|| {
            git_or_log::<()>(
                "read the tree of HEAD",
                folder.path(),
                Err(git2::Error::from_str("the disk is broken")),
            )
        });
        assert_eq!(given, None);
        let [(level, line)] = logged.as_slice() else {
            panic!("one line: {logged:?}");
        };
        assert_eq!(*level, Level::WARN);
        assert!(line.contains("could not read the tree of HEAD"), "{line}");
        assert!(line.contains("the disk is broken"), "{line}");
        assert!(line.contains(&format!("{:?}", folder.path())), "{line}");
    }
}
