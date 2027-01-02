//! The worktrees of a repository as git has them. libgit2 reads them, the program `git` makes and removes
//! them, as only it runs the hooks and the filters of the user.
//!
//! The calls run where they are called and wait for nobody: a hook of a checkout can run for minutes, and
//! nothing else is to wait for it.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};
use fs::without_links;
use git::{Error, WorkspaceRepository, keep_in_trash, run};
use git2::{
    BranchType, ErrorCode, Oid, Repository, Status, StatusOptions,
    WorktreeLockStatus,
};
use process::Environment;

/// More commits are not looked for, so many are not read one by one anyway.
const COMMITS: usize = 1000;

/// What nobody misses, and version control of another kind, which is not to be asked about.
const OF_SYSTEMS: [&str; 6] =
    [".git", ".svn", ".hg", "CVS", ".DS_Store", "Thumbs.db"];

/// A worktree as git has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Without links, as far as it is there.
    pub path: PathBuf,
    /// What it is on.
    pub head: Head,
    /// The folder is not on the disk.
    pub is_missing: bool,
    /// Why git was told to keep it. The reason can be empty.
    pub locked: Option<String>,
}

/// What a worktree is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Head {
    /// The name of the branch.
    Branch(String),
    /// The id of the commit, it is on no branch.
    Commit(String),
}

/// What goes away with a worktree.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Loss {
    /// The branch it is on.
    pub branch: Option<String>,
    /// The changed files and those git does not know, from the folder, with the time of the last change.
    pub files: Vec<(String, Option<SystemTime>)>,
    /// What git ignores, a folder ends in `/`.
    pub ignored: Vec<String>,
    /// The commits that nothing but its branch leads to, the last one first.
    pub commits: Vec<String>,
}

/// A worktree to be made.
#[derive(Clone, Copy, Debug)]
pub(crate) struct New<'a> {
    pub branch: &'a str,
    /// Where a new branch begins, `None` is the last commit of the folder that is asked.
    pub from: Option<&'a str>,
    /// The full path of its folder, which is not there yet.
    pub path: &'a Path,
}

/// The worktrees of the repository of `folder`, but for the main one and the one that `folder` is in. A
/// folder in no repository has none.
///
/// # Errors
///
/// Fails when git cannot read the repository.
pub fn list(folder: &Path) -> Result<Vec<Found>, Error> {
    list_of(folder)
        .map_err(|error| Error::of("The worktrees cannot be read", &error))
}

/// The main folder of the repository that `folder` is a worktree of. `None` for any other folder, also for one
/// inside of a worktree, and when the repository has no main folder.
///
/// # Errors
///
/// Fails when git cannot read the repository.
pub(crate) fn main_of(folder: &Path) -> Result<Option<PathBuf>, Error> {
    main_folder(folder)
        .map_err(|error| Error::of("The repository cannot be read", &error))
}

fn main_folder(folder: &Path) -> Result<Option<PathBuf>> {
    let Some(files) = WorkspaceRepository::find(folder)? else {
        return Ok(None);
    };
    let is_root = without_links(&files.root) == without_links(folder);
    if !is_root || !files.repo.is_worktree() {
        return Ok(None);
    }
    let main = Repository::open(files.repo.commondir())?;
    let main = main.workdir().filter(|it| it.is_dir());
    Ok(main.map(without_links))
}

fn list_of(folder: &Path) -> Result<Vec<Found>> {
    let Some(files) = WorkspaceRepository::find(folder)? else {
        return Ok(Vec::new());
    };
    let own = without_links(&files.root);
    let mut found = Vec::new();
    for name in &files.repo.worktrees()? {
        let Ok(Some(name)) = name else {
            tracing::warn!("a worktree is left out, its name is no text");
            continue;
        };
        match worktree(&files.repo, name) {
            Ok(worktree) if worktree.path == own => {}
            Ok(worktree) => found.push(worktree),
            // git writes the files of a new one one by one, and another program can remove one now.
            Err(error) => {
                tracing::debug!("the worktree {name} is left out: {error:#}");
            }
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

fn refused(reason: impl Into<String>) -> anyhow::Error {
    Error::refused(reason).into()
}

fn worktree(repo: &Repository, name: &str) -> Result<Found> {
    let known = repo.find_worktree(name)?;
    // Read from there and not from the folder, which can be gone.
    let head = repo.commondir().join("worktrees").join(name).join("HEAD");
    let head = fs::read_to_string(&head)?;
    let head = match head.trim().strip_prefix("ref: ") {
        Some(name) => {
            let branch = name.strip_prefix("refs/heads/").unwrap_or(name);
            Head::Branch(branch.to_string())
        }
        None => Head::Commit(head.trim().to_string()),
    };
    Ok(Found {
        path: without_links(known.path()),
        head,
        is_missing: !known.path().is_dir(),
        locked: match known.is_locked()? {
            WorktreeLockStatus::Unlocked => None,
            WorktreeLockStatus::Locked(reason) => {
                Some(reason.unwrap_or_default().trim().to_string())
            }
        },
    })
}

/// Makes a worktree with its folder: over the branch when it exists, here or in a remote repository, and
/// else over a new one.
///
/// # Errors
///
/// [`Error::Refused`] with what git or a hook has against it, and when the place or the
/// branch is taken.
pub(crate) fn add(
    folder: &Path,
    new: New,
    environment: &Environment,
) -> Result<(), Error> {
    add_to(folder, new, environment)
        .map_err(|error| Error::of("The worktree was not added", &error))
}

fn add_to(folder: &Path, new: New, environment: &Environment) -> Result<()> {
    let files = repository_of(folder)?;
    let repo = &files.repo;
    let is_known = match repo.find_branch(new.branch, BranchType::Local) {
        Ok(_) => true,
        // git itself says what is wrong with a name that cannot be.
        Err(error)
            if matches!(
                error.code(),
                ErrorCode::NotFound | ErrorCode::InvalidSpec
            ) =>
        {
            new.from.is_none() && is_in_remote(repo, new.branch)?
        }
        Err(error) => return Err(error.into()),
    };
    if is_known && new.from.is_some() {
        return Err(refused(format!(
            "The branch {} exists already, so it cannot begin elsewhere",
            new.branch
        )));
    }
    // git would make the branch first, refuse the folder then, and leave the branch behind.
    let is_free = match fs::read_dir(new.path) {
        Ok(mut entries) => entries.next().is_none(),
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    };
    if !is_free {
        let path = new.path.display();
        return Err(refused(format!("{path} already exists")));
    }
    let [worktree, add] = ["worktree", "add"].map(OsStr::new);
    let (branch, path) = (OsStr::new(new.branch), new.path.as_os_str());
    let made = if is_known {
        run(&files.root, &[worktree, add, path, branch], environment)
    } else {
        let from = match new.from {
            // As an id it cannot be an option of git.
            Some(from) => {
                let found = repo.revparse_single(from);
                let commit = found.and_then(|it| it.peel_to_commit());
                let commit = commit.map_err(|error| {
                    tracing::debug!("{from} is no commit: {error}");
                    refused(format!("There is no commit or branch {from}"))
                })?;
                commit.id().to_string()
            }
            None => "HEAD".to_string(),
        };
        let from = OsStr::new(&from);
        run(
            &files.root,
            &[worktree, add, OsStr::new("-b"), branch, path, from],
            environment,
        )
    };
    let Err(error) = made else {
        return Ok(());
    };
    // A hook that fails after the checkout leaves a worktree that can be worked in.
    let path = without_links(new.path);
    let is_there = list_of(folder)?
        .iter()
        .any(|it| it.path == path && !it.is_missing);
    if is_there {
        let path = new.path.display();
        tracing::warn!("the worktree {path} was made, but: {error}");
        return Ok(());
    }
    Err(error.into())
}

fn repository_of(folder: &Path) -> Result<WorkspaceRepository> {
    WorkspaceRepository::find(folder)?.ok_or_else(|| {
        refused(format!("{} is in no git repository", folder.display()))
    })
}

/// Whether a remote repository had the branch when it was asked last. git makes a local one after it.
fn is_in_remote(repo: &Repository, branch: &str) -> Result<bool> {
    for known in repo.branches(Some(BranchType::Remote))? {
        let (known, _) = known?;
        let name = known.name()?.and_then(|name| name.split_once('/'));
        if name.is_some_and(|(_, name)| name == branch) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Keeps git from taking the files in `path` for new ones of the repository of `folder`. It writes to
/// `info/exclude`, which is only of this computer, and only when nothing else ignores them.
///
/// # Errors
///
/// Fails when the folder is in no repository or `info/exclude` cannot be written.
pub(crate) fn ignore(folder: &Path, path: &Path) -> Result<(), Error> {
    ignore_in(folder, path)
        .map_err(|error| Error::of("The worktree was not added", &error))
}

fn ignore_in(folder: &Path, path: &Path) -> Result<()> {
    let files = repository_of(folder)?;
    let Ok(inside) = path.strip_prefix(&files.root) else {
        return Ok(());
    };
    // Whether it is a folder says only the slash, it need not be there.
    let pattern = format!("{}/", inside.display());
    if files.repo.is_path_ignored(&pattern)? {
        return Ok(());
    }
    let info = files.repo.commondir().join("info");
    fs::create_dir_all(&info)?;
    let file = info.join("exclude");
    let mut text = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error).context("info/exclude cannot be read"),
    };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    fs::write(&file, format!("{text}/{pattern}\n"))
        .context("info/exclude cannot be written")
}

/// What would be lost with the worktree over `path`. One that must not be removed is refused.
///
/// # Errors
///
/// [`Error::Refused`] when the worktree is unknown, locked or has another one in its
/// folder.
pub(crate) fn loss(folder: &Path, path: &Path) -> Result<Loss, Error> {
    loss_of(folder, path)
        .map(|(_, loss)| loss)
        .map_err(|error| Error::of("The worktree cannot be read", &error))
}

fn loss_of(folder: &Path, path: &Path) -> Result<(Found, Loss)> {
    let all = list_of(folder)?;
    let found = all.iter().find(|it| it.path == path).cloned();
    let Some(found) = found else {
        return Err(refused("git knows nothing of the worktree any more"));
    };
    if let Some(reason) = &found.locked {
        let reason = match reason.as_str() {
            "" => String::new(),
            reason => format!(" ({reason})"),
        };
        return Err(refused(format!(
            "The worktree is locked{reason}. When nothing works in it, `git worktree unlock` \
             in a terminal lets it go"
        )));
    }
    let is_inside = |it: &&Found| it.path != path && it.path.starts_with(path);
    if let Some(inner) = all.iter().find(is_inside) {
        return Err(refused(format!(
            "Another worktree is in its folder, remove it first: {}",
            inner.path.display()
        )));
    }

    let repo = repository_of(folder)?.repo;
    let mut loss = Loss {
        commits: commits_only_of(&repo, &found.head)?,
        ..Loss::default()
    };
    if let Head::Branch(branch) = &found.head {
        loss.branch = Some(branch.clone());
    }
    if !found.is_missing {
        files_of(path, &mut loss)?;
    }
    Ok((found, loss))
}

/// The commits that no other branch, no branch of a remote repository and no tag leads to.
fn commits_only_of(repo: &Repository, head: &Head) -> Result<Vec<String>> {
    let (tip, own) = match head {
        Head::Commit(id) => (Oid::from_str(id)?, None),
        Head::Branch(branch) => {
            let name = format!("refs/heads/{branch}");
            match repo.refname_to_id(&name) {
                Ok(tip) => (tip, Some(name)),
                // It has no commit yet.
                Err(error) if error.code() == ErrorCode::NotFound => {
                    return Ok(Vec::new());
                }
                Err(error) => return Err(error.into()),
            }
        }
    };
    let mut walk = repo.revwalk()?;
    walk.push(tip)?;
    for reference in repo.references()? {
        let reference = reference?;
        let name = String::from_utf8_lossy(reference.name_bytes());
        let is_lead = ["refs/heads/", "refs/remotes/", "refs/tags/"]
            .iter()
            .any(|kind| name.starts_with(kind));
        if !is_lead || own.as_deref() == Some(&*name) {
            continue;
        }
        // A tag can be of something else than of a commit.
        if let Ok(commit) = reference.peel_to_commit() {
            walk.hide(commit.id())?;
        }
    }
    walk.take(COMMITS)
        .map(|id| {
            let commit = repo.find_commit(id?)?;
            let summary = commit.summary_bytes().unwrap_or_default();
            let id = commit.id().to_string();
            Ok(format!("{} {}", &id[..7], String::from_utf8_lossy(summary)))
        })
        .collect()
}

fn files_of(path: &Path, loss: &mut Loss) -> Result<()> {
    let repo = Repository::open(path)?;
    if repo.path().join("modules").exists() {
        return Err(refused(
            "The worktree has submodules of its own. Remove it in a terminal",
        ));
    }
    let mut options = StatusOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .include_ignored(true);
    for entry in repo.statuses(Some(&mut options))?.iter() {
        let name = String::from_utf8_lossy(entry.path_bytes()).into_owned();
        let last = name.rsplit('/').find(|part| !part.is_empty());
        if entry.status() == Status::IGNORED {
            if !last.is_some_and(|name| OF_SYSTEMS.contains(&name)) {
                loss.ignored.push(name);
            }
            continue;
        }
        if path.join(&name).join(".git").exists() {
            return Err(refused(format!(
                "{name} is a repository of its own in the worktree, move it elsewhere first"
            )));
        }
        let modified = match path.join(&name).symlink_metadata() {
            Ok(found) => Some(found.modified()?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        loss.files.push((name, modified));
    }
    Ok(())
}

/// Removes the worktree over `path` with its folder, and its branch when `with_branch`. When it would
/// lose something else than `agreed`, nothing is removed. What was in the files goes to the trash first.
///
/// # Errors
///
/// Those of [`loss`], and [`Error::Refused`] when something else than `agreed` would be
/// lost or git refuses it.
pub(crate) fn remove(
    folder: &Path,
    path: &Path,
    agreed: &Loss,
    with_branch: bool,
    environment: &Environment,
) -> Result<(), Error> {
    remove_from(folder, path, agreed, with_branch, environment)
        .map_err(|error| Error::of("The worktree was not removed", &error))
}

fn remove_from(
    folder: &Path,
    path: &Path,
    agreed: &Loss,
    with_branch: bool,
    environment: &Environment,
) -> Result<()> {
    let (found, loss) = loss_of(folder, path)?;
    // What git ignores can come at any time, such as a log.
    let is_agreed = loss.files == agreed.files
        && loss.commits == agreed.commits
        && loss.branch == agreed.branch;
    if !is_agreed {
        return Err(refused(
            "The worktree has changed meanwhile, so nothing was removed",
        ));
    }
    if !found.is_missing {
        let files = repository_of(path)?;
        let ignored = loss.ignored.iter().filter(|it| !it.ends_with('/'));
        let kept = loss.files.iter().map(|(path, _)| path).chain(ignored);
        let kept: Vec<_> = kept.map(PathBuf::from).collect();
        let head = match files.repo.head().and_then(|head| head.peel_to_tree()) {
            Ok(head) => Some(head),
            Err(error) if error.code() == ErrorCode::UnbornBranch => None,
            Err(error) => {
                return Err(error).context("The last commit cannot be read");
            }
        };
        keep_in_trash(&files, head.as_ref(), kept.iter())?;
    }

    let root = repository_of(folder)?.root;
    let mut arguments = vec!["worktree", "remove"];
    // git refuses one with changes, and the user has agreed to these.
    if !loss.files.is_empty() {
        arguments.push("--force");
    }
    let mut arguments: Vec<_> = arguments.into_iter().map(OsStr::new).collect();
    arguments.push(path.as_os_str());
    run(&root, &arguments, environment)?;

    if let Some(branch) = loss.branch.filter(|_| with_branch) {
        let arguments = ["branch", "--quiet", "-D", "--", &branch].map(OsStr::new);
        run(&root, &arguments, environment).map_err(|error| {
            refused(format!(
                "The worktree was removed, but its branch stays: {error}"
            ))
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
