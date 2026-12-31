//! What git says of the files in a folder, read by libgit2: the branch, the changed files and what of them
//! is staged. The program `git` makes the changes, see `write`.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use git2::{
    Delta, DiffFindOptions, DiffOptions, Oid, Repository, RepositoryState, Tree,
};

use crate::repository::WorkspaceRepository;
use crate::{ChangeKind, Error, LineCounts, Operation, Staged};

/// How many pairs of files are compared at most, to find the renamed ones.
const COMPARED_AT_MOST: usize = 200 * 200;

/// What git says of a folder, with the full paths of the files.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct State {
    /// The name of the branch, or of what HEAD is on. `None` in a folder that is in no repository.
    pub branch: Option<String>,
    /// HEAD is on no branch, so nothing but itself would lead to a new commit.
    pub is_detached: bool,
    /// What git was told to do and has not finished.
    pub operation: Option<Operation>,
    pub diffs: Vec<FileDiff>,
    /// What else is known of each of `diffs`, in the same order.
    pub states: Vec<ChangeState>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChangeState {
    pub staged: Staged,
    /// `None` for a file that is binary or large, and where too many files are changed.
    pub lines: Option<LineCounts>,
}

/// A changed file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileDiff {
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
    pub fn path(&self) -> &PathBuf {
        match self {
            Self::Modified(path)
            | Self::Added(path)
            | Self::Deleted(path)
            | Self::Conflicted(path)
            | Self::Renamed { new: path, .. } => path,
        }
    }

    pub fn old_path(&self) -> Option<&PathBuf> {
        match self {
            Self::Renamed { old, .. } => Some(old),
            _ => None,
        }
    }

    pub fn kind(&self) -> ChangeKind {
        match self {
            Self::Modified(_) => ChangeKind::Modified,
            Self::Added(_) => ChangeKind::Added,
            Self::Deleted(_) => ChangeKind::Deleted,
            Self::Renamed { .. } => ChangeKind::Renamed,
            Self::Conflicted(_) => ChangeKind::Conflicted,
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

fn git_delta_format(
    files: &WorkspaceRepository,
    delta: &git2::DiffDelta,
) -> Option<(Delta, Oid, PathBuf)> {
    match delta.status() {
        Delta::Added | Delta::Untracked => Some((
            Delta::Added,
            delta.new_file().id(),
            delta.new_file().path().map(|p| files.path_of(p))?,
        )),
        Delta::Deleted => Some((
            Delta::Deleted,
            delta.old_file().id(),
            delta.old_file().path().map(|p| files.path_of(p))?,
        )),
        Delta::Modified => Some((
            Delta::Modified,
            delta.new_file().id(),
            delta.new_file().path().map(|p| files.path_of(p))?,
        )),
        _ => None,
    }
}

/// The old and the new path of each staged rename that git finds among `paths` by what the texts
/// have in common.
fn similar_files<'a>(
    repo: &Repository,
    head: Option<&git2::Tree>,
    paths: impl Iterator<Item = &'a Path>,
) -> Result<Vec<(PathBuf, PathBuf)>, git2::Error> {
    let mut options = DiffOptions::new();
    options.disable_pathspec_match(true);
    for path in paths {
        options.pathspec(path);
    }
    let mut diff = repo.diff_tree_to_index(head, None, Some(&mut options))?;
    diff.find_similar(Some(DiffFindOptions::new().renames(true)))?;
    let renamed = diff
        .deltas()
        .filter(|delta| delta.status() == Delta::Renamed);
    Ok(renamed
        .filter_map(|delta| {
            let (old, new) = (delta.old_file().path()?, delta.new_file().path()?);
            Some((old.to_path_buf(), new.to_path_buf()))
        })
        .collect())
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

/// A change as git has it, with the id of the text that it is told from.
type Change = (Delta, Oid, PathBuf);

/// What git says of the files, before the renamed ones are known.
struct Deltas {
    /// First those of the files against the index, then those of the index against the last commit.
    all: Vec<Change>,
    /// How many of them are of the files.
    unstaged: usize,
    /// The new and the deleted ones in the index, by git's names.
    added: Vec<(usize, PathBuf)>,
    deleted: Vec<(usize, PathBuf)>,
    conflicted: Vec<PathBuf>,
}

fn deltas_of(
    files: &WorkspaceRepository,
    head: Option<&Tree>,
    workspace_path: &Path,
) -> Result<Deltas> {
    let repo = &files.repo;
    let mut deltas = Vec::new();
    let mut diff_options = DiffOptions::new();
    let diff = repo.diff_index_to_workdir(
        None,
        Some(
            diff_options
                .include_untracked(true)
                .recurse_untracked_dirs(true),
        ),
    );
    let diff = diff.context("The files cannot be compared with the index")?;
    let mut conflicted = Vec::new();
    for delta in diff.deltas() {
        if delta.status() == Delta::Conflicted {
            let path = delta.new_file().path().or(delta.old_file().path());
            conflicted.extend(path.map(|path| files.path_of(path)));
        } else if let Some(delta) = git_delta_format(files, &delta) {
            deltas.push(delta);
        }
    }
    let unstaged = deltas.len();

    let (mut added, mut deleted) = (Vec::new(), Vec::new());
    if let Some(staged_diff) = git_or_log(
        "compare the index with HEAD, what is staged is not shown",
        workspace_path,
        repo.diff_tree_to_index(head, None, None),
    ) {
        for delta in staged_diff.deltas() {
            let of_its_kind = match delta.status() {
                Delta::Added => Some(&mut added),
                Delta::Deleted => Some(&mut deleted),
                _ => None,
            };
            if let (Some(paths), Some(path)) = (of_its_kind, delta.new_file().path())
            {
                paths.push((deltas.len(), path.to_path_buf()));
            }
            deltas.extend(git_delta_format(files, &delta));
        }
    }
    Ok(Deltas {
        all: deltas,
        unstaged,
        added,
        deleted,
        conflicted,
    })
}

/// The files that were renamed, each with whether it is edited too, and the deltas that they are made of.
fn renames_of(
    known: &Deltas,
    repo: &Repository,
    head: Option<&Tree>,
    workspace_path: &Path,
) -> (Vec<Rename>, HashSet<usize>) {
    let (deltas, unstaged) = (&known.all, known.unstaged);
    let (mut added, mut deleted) = (known.added.clone(), known.deleted.clone());
    // One that is staged and gone from the disk since was not renamed to anything.
    let gone: HashSet<PathBuf> = deltas[..unstaged]
        .iter()
        .filter(|(kind, _, _)| *kind == Delta::Deleted)
        .map(|(_, _, path)| path.clone())
        .collect();
    added.retain(|(i, _)| !gone.contains(&deltas[*i].2));

    // Those with the same text first, of which there can be thousands.
    let mut deleted_by_id: HashMap<Oid, VecDeque<usize>> = HashMap::new();
    for (i, (kind, id, _)) in deltas.iter().enumerate() {
        if *kind == Delta::Deleted {
            deleted_by_id.entry(*id).or_default().push_back(i);
        }
    }
    // Each with whether it is edited too.
    let mut renames = Vec::new();
    let mut renamed_deltas = HashSet::new();
    for (added_index, (kind, id, new)) in deltas.iter().enumerate() {
        if *kind != Delta::Added || gone.contains(new) {
            continue;
        }
        let Some(same) = deleted_by_id.get_mut(id) else {
            continue;
        };
        // One that is in the index and gone from the disk is both, with one path.
        let Some(at) = same.iter().position(|i| deltas[*i].2 != *new) else {
            continue;
        };
        if let Some(deleted_index) = same.remove(at) {
            renames.push(((deltas[deleted_index].2.clone(), new.clone()), false));
            renamed_deltas.extend([added_index, deleted_index]);
        }
    }

    added.retain(|(i, _)| !renamed_deltas.contains(i));
    deleted.retain(|(i, _)| !renamed_deltas.contains(i));
    // Each is compared with each, and this runs after every save.
    if !added.is_empty()
        && !deleted.is_empty()
        && added.len() * deleted.len() <= COMPARED_AT_MOST
    {
        let paths = || added.iter().chain(&deleted).map(|(_, path)| path.as_path());
        // It fails where git lacks an old text, as in a partial clone.
        let pairs = git_or_log(
            "find the renamed files, they are shown as added and deleted",
            workspace_path,
            similar_files(repo, head, paths()),
        )
        .unwrap_or_default();
        let index_of = |all: &[(usize, PathBuf)], path: &Path| {
            all.iter().find(|(_, p)| p == path).map(|(i, _)| *i)
        };
        for (old, new) in pairs {
            if let Some(old) = index_of(&deleted, &old)
                && let Some(new) = index_of(&added, &new)
            {
                renames.push(((deltas[old].2.clone(), deltas[new].2.clone()), true));
                renamed_deltas.extend([old, new]);
            }
        }
    }
    (renames, renamed_deltas)
}

/// The old and the new path, and whether the text is another one too.
type Rename = ((PathBuf, PathBuf), bool);

/// One change for each file, in the order of their paths.
fn file_diffs_of(
    known: Deltas,
    renames: Vec<Rename>,
    mut renamed_deltas: HashSet<usize>,
) -> Vec<FileDiff> {
    let Deltas {
        all: deltas,
        unstaged,
        conflicted,
        ..
    } = known;
    let mut file_diffs = Vec::new();
    for ((old, new), mut edited) in renames {
        for (i, delta) in deltas.iter().enumerate() {
            if delta.0 == Delta::Modified && delta.2 == new {
                edited = true;
                renamed_deltas.insert(i);
            }
        }
        file_diffs.push(FileDiff::Renamed { old, new, edited });
    }
    // A file can be staged and changed again since, which is still one change.
    let mut left: BTreeMap<&Path, Kinds> = BTreeMap::new();
    for (i, (kind, _, path)) in deltas.iter().enumerate() {
        if !renamed_deltas.contains(&i) {
            let kinds = left.entry(path).or_default();
            let side = if i < unstaged {
                &mut kinds.unstaged
            } else {
                &mut kinds.staged
            };
            side.push(*kind);
        }
    }
    file_diffs.extend(left.into_iter().map(|(path, kinds)| kinds.of(path.into())));
    // Where git has a conflict, it says so of the file and nothing else.
    file_diffs.retain(|diff| !conflicted.contains(diff.path()));
    file_diffs.extend(conflicted.into_iter().map(FileDiff::Conflicted));
    file_diffs.sort_by_key(|diff| diff.path().clone());
    file_diffs
}

/// What of each change is staged, and how many lines it has.
fn states_of(
    file_diffs: &[FileDiff],
    [of_folder, of_index]: [&HashSet<PathBuf>; 2],
    counts: &HashMap<PathBuf, LineCounts>,
) -> Vec<ChangeState> {
    let states = file_diffs.iter().map(|diff| {
        let is_in = |paths: &HashSet<PathBuf>| {
            let old = match diff {
                FileDiff::Renamed { old, .. } => paths.contains(old),
                _ => false,
            };
            old || paths.contains(diff.path())
        };
        ChangeState {
            staged: match (is_in(of_index), is_in(of_folder)) {
                (true, false) => Staged::Yes,
                (true, true) => Staged::Partly,
                (false, _) => Staged::No,
            },
            lines: counts.get(diff.path()).copied(),
        }
    });
    states.collect()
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
    let deltas = deltas_of(files, head.as_ref(), workspace_path)?;
    let paths = |deltas: &[Change]| -> HashSet<PathBuf> {
        deltas.iter().map(|(_, _, path)| path.clone()).collect()
    };
    let (of_folder, of_index) = deltas.all.split_at(deltas.unstaged);
    let (of_folder, of_index) = (paths(of_folder), paths(of_index));
    let (renames, renamed_deltas) =
        renames_of(&deltas, repo, head.as_ref(), workspace_path);
    let file_diffs = file_diffs_of(deltas, renames, renamed_deltas);

    let counts = if file_diffs.is_empty() || file_diffs.len() > COUNTED_FILES {
        HashMap::new()
    } else {
        // Texts are compared only when the list has a file that was renamed and edited.
        let is_edited =
            |diff: &FileDiff| matches!(diff, FileDiff::Renamed { edited: true, .. });
        let exact_only = !file_diffs.iter().any(is_edited);
        git_or_log(
            "count the changed lines",
            workspace_path,
            changed_lines(files, head.as_ref(), exact_only),
        )
        .unwrap_or_default()
    };
    let states = states_of(&file_diffs, [&of_folder, &of_index], &counts);
    Ok(State {
        branch: Some(branch),
        is_detached,
        operation: operation(repo.state()),
        diffs: file_diffs,
        states,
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

/// How a file differs between the index and the folder, and between the last commit and the index.
#[derive(Default)]
struct Kinds {
    unstaged: Vec<Delta>,
    staged: Vec<Delta>,
}

impl Kinds {
    /// The one change between the last commit and the folder.
    fn of(&self, path: PathBuf) -> FileDiff {
        // A file in the place of a link, or the other way round, is told as deleted and added.
        let one = |kinds: &[Delta]| match kinds {
            [] => None,
            [kind] => Some(*kind),
            _ => Some(Delta::Modified),
        };
        match (one(&self.staged), one(&self.unstaged)) {
            (Some(Delta::Added), _) | (None, Some(Delta::Added)) => {
                FileDiff::Added(path)
            }
            (None | Some(Delta::Modified), Some(Delta::Deleted))
            | (Some(Delta::Deleted), None) => FileDiff::Deleted(path),
            _ => FileDiff::Modified(path),
        }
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
