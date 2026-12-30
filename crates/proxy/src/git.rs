//! What git says of the folder of a workspace, read by libgit2: the branch, the changed files, the text
//! of the last commit. The program `git` makes the changes, see `git_write`.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, anyhow};
use git2::{
    Delta, DiffFindOptions, DiffOptions, Oid, Repository, RepositoryOpenFlags,
    RepositoryState, Tree,
};
use lsp_types::Url;
use rpc::source_control::{
    ChangeState, DiffInfo, FileDiff, LineCounts, Operation, Staged,
};

/// How many pairs of files are compared at most, to find the renamed ones.
const COMPARED_AT_MOST: usize = 200 * 200;

/// The folder of `repo` itself and the one with its branches, which a worktree has elsewhere.
pub(crate) fn git_folders(repo: &Repository) -> (PathBuf, PathBuf) {
    // Where no canonical path is known, git's own is used.
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.into());
    (real(repo.path()), real(repo.commondir()))
}

/// The folders where git has its commits, its branches, what is staged and what it ignores, each with
/// whether what is below it counts too, but for those the workspace's own watch covers.
pub(crate) fn git_folders_outside(workspace: &Path) -> Vec<(PathBuf, bool)> {
    let found = WorkspaceRepository::of(workspace);
    let Some(WorkspaceRepository { repo, .. }) =
        git_or_log("open the repository", workspace, found)
    else {
        return Vec::new();
    };
    // Without a canonical path the given one is used.
    let workspace = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.into());
    let (own, common) = git_folders(&repo);
    let mut folders = vec![
        (common.join("refs"), true),
        (common.join("info"), false),
        // What there is of worktrees, which others make and remove too.
        (common.join("worktrees"), true),
        (own.clone(), false),
    ];
    if common != own {
        folders.push((common, false));
    }
    folders.retain(|(folder, _)| !folder.starts_with(&workspace));
    folders
}

pub(crate) fn git_init(workspace_path: &Path) -> Result<()> {
    // Whatever keeps git from finding a repository, making one tells if it cannot be made.
    if Repository::discover(workspace_path).is_err() {
        Repository::init(workspace_path)?;
    }
    Ok(())
}

/// The repository a workspace is in, with the paths its files have for Lapce.
pub struct WorkspaceRepository {
    /// As libgit2 has opened it.
    pub repo: Repository,
    workspace: PathBuf,
    /// The workspace's own path in the repository, where it is in the repository's folder.
    inside: Option<PathBuf>,
    /// The repository's folder, by the workspace's own path to it where that has it.
    pub root: PathBuf,
}

impl WorkspaceRepository {
    /// The repository that `workspace` is in.
    ///
    /// # Errors
    ///
    /// Fails when git finds none there, or one that has no working folder.
    pub fn of(workspace: &Path) -> Result<Self> {
        // `Repository::discover` forgets the folder of a `.git` file that names another.
        let repo = Repository::open_ext(
            workspace,
            RepositoryOpenFlags::CROSS_FS,
            &[] as &[&Path],
        )?;
        let root = repo
            .workdir()
            .ok_or_else(|| anyhow!("The repository has no working folder"))?;
        // git follows links on its way to the folder.
        let real =
            |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let real_root = real(root);
        let inside = real(workspace)
            .strip_prefix(&real_root)
            .ok()
            .map(Path::to_path_buf);
        let root = inside
            .as_ref()
            .and_then(|inside| {
                workspace.ancestors().nth(inside.components().count())
            })
            .filter(|above| real(above) == real_root)
            .map_or_else(|| root.components().collect(), Path::to_path_buf);
        Ok(Self {
            workspace: workspace.to_path_buf(),
            inside,
            root,
            repo,
        })
    }

    /// The path of the file that git knows as `path`.
    pub(crate) fn path_of(&self, path: &Path) -> PathBuf {
        self.inside
            .as_ref()
            .and_then(|inside| path.strip_prefix(inside).ok())
            .map_or_else(|| self.root.join(path), |path| self.workspace.join(path))
            .components()
            .collect()
    }

    /// What git knows the file at `path` as.
    pub(crate) fn path_in_git(&self, path: &Path) -> Result<PathBuf> {
        if let Some(inside) = &self.inside
            && let Ok(path) = path.strip_prefix(&self.workspace)
        {
            return Ok(inside.join(path));
        }
        Ok(path.strip_prefix(&self.root)?.to_path_buf())
    }
}

pub(crate) fn git_checkout(workspace_path: &Path, reference: &str) -> Result<()> {
    let WorkspaceRepository { repo, .. } = WorkspaceRepository::of(workspace_path)?;
    let checkout = || {
        let (object, found) = repo.revparse_ext(reference)?;
        repo.checkout_tree(&object, None)?;
        match found.as_ref().map(|found| found.name()).transpose()? {
            Some(name) => repo.set_head(name)?,
            None => repo.set_head_detached(object.id())?,
        }
        Ok::<_, anyhow::Error>(())
    };
    checkout().with_context(|| reference.to_string())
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

/// What `result` has, or `None` with its error logged. That git has no repository, no commit or
/// no such object is how a folder is that is not under git, or not yet: DEBUG. Any other error
/// is a failure of git that leaves the app without git's state: WARN.
pub(crate) fn git_or_log<T, E: Into<anyhow::Error>>(
    what: &str,
    workspace: &Path,
    result: Result<T, E>,
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(err) => {
            let err: anyhow::Error = err.into();
            let is_absent = err.downcast_ref::<git2::Error>().is_some_and(|err| {
                use git2::ErrorCode::{NotFound, UnbornBranch};
                matches!(err.code(), NotFound | UnbornBranch)
            });
            if is_absent {
                tracing::debug!("git in {workspace:?}: could not {what}: {err:#}");
            } else {
                tracing::warn!("git in {workspace:?}: could not {what}: {err:#}");
            }
            None
        }
    }
}

/// The branch, or the first signs of the commit when HEAD is on none.
fn name_of_head(
    repo: &Repository,
    workspace_path: &Path,
    is_detached: bool,
) -> Option<String> {
    let log = |what: &str| format!("{what}, its changes are not shown");
    Some(match repo.head() {
        // The name of a HEAD without a branch would be only `HEAD`.
        Ok(head) if is_detached => head.target().map_or_else(String::new, |id| {
            id.to_string().chars().take(SHORT_ID).collect()
        }),
        Ok(head) => git_or_log(
            &log("read the name of the branch"),
            workspace_path,
            head.shorthand(),
        )?
        .to_string(),
        // A repository without a commit, or with a HEAD that names nothing, has no branch.
        Err(err) => {
            tracing::debug!("git in {workspace_path:?} has no branch: {err:#}");
            "(No branch)".to_owned()
        }
    })
}

fn branches_of(repo: &Repository, workspace_path: &Path) -> Option<Vec<String>> {
    let log = |what: &str| format!("{what}, its changes are not shown");
    let mut branches = Vec::new();
    for branch in git_or_log(
        &log("list the branches"),
        workspace_path,
        repo.branches(None),
    )? {
        let (branch, _) = git_or_log(&log("read a branch"), workspace_path, branch)?;
        let name =
            git_or_log(&log("read a branch's name"), workspace_path, branch.name())?;
        let Some(name) = name else {
            tracing::warn!(
                "git in {workspace_path:?}: a branch's name is not UTF-8, its \
                 changes are not shown"
            );
            return None;
        };
        branches.push(name.to_string());
    }
    Some(branches)
}

fn tags_of(repo: &Repository, workspace_path: &Path) -> Vec<String> {
    let mut tags = Vec::new();
    if let Some(git_tags) =
        git_or_log("list the tags", workspace_path, repo.tag_names(None))
    {
        for tag in &git_tags {
            // One whose name is not UTF-8 is left out.
            let Some(Some(tag)) = git_or_log("read a tag", workspace_path, tag)
            else {
                continue;
            };
            tags.push(tag.to_owned());
        }
    }
    tags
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
) -> Option<Deltas> {
    let repo = &files.repo;
    let log = |what: &str| format!("{what}, its changes are not shown");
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
    let diff = git_or_log(
        &log("compare the files with the index"),
        workspace_path,
        diff,
    )?;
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
    Some(Deltas {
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

pub(crate) fn git_diff_new(workspace_path: &Path) -> Option<DiffInfo> {
    let files = git_or_log(
        "open the repository",
        workspace_path,
        WorkspaceRepository::of(workspace_path),
    )?;
    let repo = &files.repo;
    let is_detached = git_or_log(
        "look whether HEAD is on a branch",
        workspace_path,
        repo.head_detached(),
    )
    .unwrap_or_default();
    let name = name_of_head(repo, workspace_path, is_detached)?;
    let branches = branches_of(repo, workspace_path)?;
    let tags = tags_of(repo, workspace_path);

    let head = git_or_log(
        "read the tree of HEAD",
        workspace_path,
        repo.head().and_then(|head| head.peel_to_tree()),
    );
    let deltas = deltas_of(&files, head.as_ref(), workspace_path)?;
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
            changed_lines(&files, head.as_ref(), exact_only),
        )
        .unwrap_or_default()
    };
    let states = states_of(&file_diffs, [&of_folder, &of_index], &counts);
    let lines = counts
        .values()
        .fold(LineCounts::default(), |all, one| LineCounts {
            added: all.added + one.added,
            removed: all.removed + one.removed,
        });
    Some(DiffInfo {
        head: name,
        is_detached,
        operation: operation(repo.state()),
        branches,
        tags,
        diffs: file_diffs,
        states,
        lines,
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

/// The path without `.` and `..`, by the names alone.
pub(crate) fn plain(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                plain.pop();
            }
            Component::CurDir => {}
            part => plain.push(part),
        }
    }
    plain
}

pub(crate) fn git_get_remote_file_url(
    workspace_path: &Path,
    file: &Path,
) -> Result<String> {
    let files = WorkspaceRepository::of(workspace_path)?;
    let repo = &files.repo;
    let head = repo.head()?;
    let head_name = head
        .name()
        .map_err(|err| anyhow!("The name of HEAD is not UTF-8: {err}"))?;
    let upstream = repo.branch_upstream_remote(head_name)?;
    let target_remote =
        repo.find_remote(upstream.as_str().map_err(|err| {
            anyhow!("The name of the remote is not UTF-8: {err}")
        })?)?;

    // Grab URL part of remote
    let remote = target_remote
        .url()
        .map_err(|e| anyhow!("Failed to convert remote to str: {e}"))?;

    let remote_url = match Url::parse(remote) {
        Ok(url) => url,
        Err(_) => {
            // Parse URL as ssh
            Url::parse(&format!("ssh://{}", remote.replacen(':', "/", 1)))?
        }
    };

    // Get host part
    let host = remote_url
        .host_str()
        .ok_or(anyhow!("Couldn't find remote host"))?;
    // Get namespace (e.g. organisation/project in case of GitHub, org/team/team/team/../project on GitLab)
    let namespace = if let Some(stripped) = remote_url.path().strip_suffix(".git") {
        stripped
    } else {
        remote_url.path()
    };

    let commit = head.peel_to_commit()?.id();

    let file_path = files.path_in_git(file)?;
    let names: Option<Vec<_>> = file_path
        .components()
        .map(|name| name.as_os_str().to_str())
        .collect();
    let file_path = names
        .ok_or(anyhow!("Couldn't convert file path to str"))?
        .join("/");

    let url = format!("https://{host}{namespace}/blob/{commit}/{file_path}");

    Ok(url)
}
