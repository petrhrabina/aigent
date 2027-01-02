//! What changes the repository: staging, a commit and throwing changes away.
//!
//! The program `git` does it. libgit2 runs no hooks, signs nothing and knows no filters of the user,
//! so a commit by it would be another one than the user has set up, and would not say so.

use std::{
    ffi::OsStr,
    io::{self, Read as _, Seek as _, SeekFrom, Write as _},
    os::unix::ffi::OsStrExt as _,
    path::{Path, PathBuf},
    process::Stdio,
};

use anyhow::{Context, Result, bail};
use git2::{ErrorCode, FileMode, Index, ObjectType, Tree};
use process::Environment;

use crate::Error;
use crate::repository::WorkspaceRepository;

/// The rules here have said no.
fn refused(reason: impl Into<String>) -> anyhow::Error {
    Error::refused(reason).into()
}

/// What leads git to a repository (`git rev-parse --local-env-vars`). Whoever was started by a hook
/// has them set to that of the hook, and git would go there in place of the folder.
const OF_ANOTHER: [&str; 15] = [
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_CONFIG",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
    "GIT_DIR",
    "GIT_GRAFT_FILE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_OBJECT_DIRECTORY",
    "GIT_PREFIX",
    "GIT_REPLACE_REF_BASE",
    "GIT_SHALLOW_FILE",
    "GIT_WORK_TREE",
];

/// Runs git in the folder of the repository and waits for its end.
///
/// # Errors
///
/// [`Error::Refused`] with what git has said when it has ended with an error, and when it is not
/// installed.
pub fn run(
    root: &Path,
    args: &[&OsStr],
    environment: &Environment,
) -> Result<(), Error> {
    ran(root, args, environment)
        .map_err(|error| Error::of("git did not run", &error))
}

fn ran(root: &Path, args: &[&OsStr], environment: &Environment) -> Result<()> {
    // A file and not a pipe: what a hook leaves running would hold a pipe open.
    let mut output = tempfile::tempfile()?;
    let mut command = environment.command("git");
    for name in OF_ANOTHER {
        command.env_remove(name);
    }
    let status = command
        .arg("-C")
        .arg(root)
        .args(args)
        // It must not wait for an answer in a terminal that nobody sees.
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(output.try_clone()?)
        .status();
    let status = match status {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(refused("The program git is not installed"));
        }
        status => status.context("The program git cannot be started")?,
    };
    if status.success() {
        return Ok(());
    }
    let mut said = Vec::new();
    output.seek(SeekFrom::Start(0))?;
    output.read_to_end(&mut said)?;
    let said = String::from_utf8_lossy(&said).trim().to_string();
    Err(if said.is_empty() {
        refused(format!("git has ended with {status}"))
    } else {
        Error::said(said).into()
    })
}

/// Runs git with paths, which are names and no patterns. They go through a file, as thousands of
/// them would not fit on the line of a command.
fn git_with(
    root: &Path,
    args: &[&str],
    paths: &[PathBuf],
    environment: &Environment,
) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut list = tempfile::NamedTempFile::new()?;
    for path in paths {
        list.write_all(path.as_os_str().as_bytes())?;
        list.write_all(&[0])?;
    }
    list.flush()?;
    let mut from = OsStr::new("--pathspec-from-file=").to_os_string();
    from.push(list.path());
    let mut all = vec![OsStr::new("--literal-pathspecs")];
    all.extend(args.iter().map(OsStr::new));
    all.extend([from.as_os_str(), OsStr::new("--pathspec-file-nul")]);
    Ok(run(root, &all, environment)?)
}

/// Puts the files into the index as they are on the disk, or takes them out of it again.
pub(crate) fn stage(
    workspace: &Path,
    paths: &[PathBuf],
    is_staged: bool,
    environment: &Environment,
) -> Result<()> {
    let files = WorkspaceRepository::of(workspace)?;
    let mut in_git = paths_in_git(&files, paths)?;
    if !is_staged {
        return git_with(&files.root, &["reset", "--quiet"], &in_git, environment);
    }
    let index = files.repo.index()?;
    for path in &in_git {
        if is_conflicted(&index, path) && has_marks(&files.root.join(path)) {
            return Err(refused(format!(
                "{} still has the marks of a conflict",
                path.display()
            )));
        }
    }
    // git refuses all of them for a path that it does not know, as the old one of a staged rename.
    in_git.retain(|path| {
        let is_there = files.root.join(path).symlink_metadata().is_ok();
        is_there || (0..4).any(|stage| index.get_path(path, stage).is_some())
    });
    git_with(&files.root, &["add", "--all"], &in_git, environment)
}

fn paths_in_git(
    files: &WorkspaceRepository,
    paths: &[PathBuf],
) -> Result<Vec<PathBuf>> {
    paths.iter().map(|path| files.path_in_git(path)).collect()
}

fn is_conflicted(index: &Index, path: &Path) -> bool {
    (1..4).any(|stage| index.get_path(path, stage).is_some())
}

/// Whether the text has the lines that git writes around the two sides of a conflict. A file that is
/// gone or no text has none.
fn has_marks(file: &Path) -> bool {
    let Ok(text) = fs::read_to_string(file) else {
        return false;
    };
    let has = |mark| text.lines().any(|line| line.starts_with(mark));
    has("<<<<<<< ") && has(">>>>>>> ")
}

/// Commits the index, with the hooks, the name and the signature that the user has set for git. It
/// takes as long as the hooks do.
pub(crate) fn commit(
    workspace: &Path,
    message: &str,
    environment: &Environment,
) -> Result<()> {
    let files = WorkspaceRepository::of(workspace)?;
    let mut text = OsStr::new("--message=").to_os_string();
    text.push(message);
    Ok(run(
        &files.root,
        &[
            OsStr::new("-c"),
            // Without a name git would make one up from that of the computer.
            OsStr::new("user.useConfigOnly=true"),
            OsStr::new("commit"),
            OsStr::new("--quiet"),
            &text,
        ],
        environment,
    )?)
}

/// Brings the files back to the last commit, in the folder and in the index. What they are now goes
/// to the trash first, all in one folder, by their paths. A file the commit does not have is gone
/// then.
pub(crate) fn throw_away(
    workspace: &Path,
    paths: &[PathBuf],
    environment: &Environment,
) -> Result<()> {
    let files = WorkspaceRepository::of(workspace)?;
    let root = &files.root;
    let head = match files.repo.head().and_then(|head| head.peel_to_tree()) {
        Ok(head) => Some(head),
        Err(error) if error.code() == ErrorCode::UnbornBranch => None,
        Err(error) => return Err(error).context("The last commit cannot be read"),
    };
    let (mut committed, mut new) = (Vec::new(), Vec::new());
    for path in paths_in_git(&files, paths)? {
        let mode = match head.as_ref().map(|head| head.get_path(&path)) {
            // A folder of the commit is not the file that is in its place now.
            Some(Ok(entry)) if entry.kind() == Some(ObjectType::Tree) => None,
            Some(Ok(entry)) => Some(entry.filemode()),
            Some(Err(error)) if error.code() != ErrorCode::NotFound => {
                return Err(error.into());
            }
            _ => None,
        };
        let is_module = mode == Some(i32::from(FileMode::Commit));
        if is_module || root.join(&path).join(".git").exists() {
            return Err(refused(format!(
                "{} is a repository of its own, its changes are thrown away in it",
                path.display()
            )));
        }
        match mode {
            Some(_) => committed.push(path),
            None => new.push(path),
        }
    }

    keep_in_trash(&files, head.as_ref(), committed.iter().chain(&new))?;
    git_with(root, &["reset", "--quiet"], &new, environment)?;
    for path in &new {
        remove(root, path)
            .with_context(|| format!("{} cannot be removed", path.display()))?;
    }
    for path in &committed {
        make_way_for(root, path)
            .with_context(|| format!("{} cannot be put back", path.display()))?;
    }
    git_with(
        root,
        &["checkout", "--quiet", "HEAD"],
        &committed,
        environment,
    )
}

/// Copies the files, and what is staged of them and nowhere else, to one folder and that to the
/// trash. A folder among the paths is left out. Nothing of them has changed when it fails.
///
/// # Errors
///
/// Fails when a file cannot be copied or the trash does not take the folder.
pub fn keep_in_trash<'a>(
    files: &WorkspaceRepository,
    head: Option<&Tree>,
    paths: impl Iterator<Item = &'a PathBuf>,
) -> Result<(), Error> {
    kept_in_trash(files, head, paths)
        .map_err(|error| Error::of("The files cannot be kept in the trash", &error))
}

fn kept_in_trash<'a>(
    files: &WorkspaceRepository,
    head: Option<&Tree>,
    paths: impl Iterator<Item = &'a PathBuf>,
) -> Result<()> {
    let index = files.repo.index()?;
    let folder = tempfile::tempdir()?;
    let name = files.root.file_name().unwrap_or(OsStr::new("repository"));
    let kept = folder.path().join(format!(
        "{} – changes thrown away in Aigent",
        name.to_string_lossy()
    ));
    for path in paths {
        let (from, to) = (files.root.join(path), kept.join(path));
        let what = || format!("{} cannot be copied to the trash", path.display());
        let present = match from.symlink_metadata() {
            Ok(found) if found.is_symlink() => {
                fs::create_dir_all(to.parent().unwrap_or(&kept))?;
                fs::symlink(fs::read_link(&from)?, &to).with_context(what)?;
                None
            }
            Ok(found) if found.is_file() => {
                fs::create_dir_all(to.parent().unwrap_or(&kept))?;
                fs::copy(&from, &to).with_context(what)?;
                Some(fs::read(&from)?)
            }
            // What is in the place of a file that is gone stays, see `make_way_for`.
            Ok(_) | Err(_) => None,
        };
        let Some(entry) = index.get_path(path, 0) else {
            continue;
        };
        let staged = files.repo.find_blob(entry.id)?;
        let is_kept = present.is_some_and(|text| text == staged.content());
        let is_committed = head
            .is_some_and(|it| it.get_path(path).is_ok_and(|it| it.id() == entry.id));
        if !is_kept && !is_committed {
            let mut staged_name = to.into_os_string();
            staged_name.push(".staged");
            let to = PathBuf::from(staged_name);
            fs::create_dir_all(to.parent().unwrap_or(&kept))?;
            fs::write(to, staged.content()).with_context(what)?;
        }
    }
    if kept.exists() {
        to_trash(&kept)
    } else {
        // They were all deleted.
        Ok(())
    }
}

fn to_trash(folder: &Path) -> Result<()> {
    if let Some(trash) = paths::Directory::trash_directory()? {
        for number in 1.. {
            let place = trash.join(number.to_string());
            if !place.exists() {
                return Ok(fs::rename(folder, place)?);
            }
        }
    }
    let trash = trash::TrashContext::new();
    // The other way asks the Finder, which the user has to allow first.
    #[cfg(target_os = "macos")]
    let trash = {
        use trash::macos::{DeleteMethod, TrashContextExtMacos as _};

        let mut trash = trash;
        trash.set_delete_method(DeleteMethod::NsFileManager);
        trash
    };
    trash
        .delete(folder)
        .context("The files cannot be moved to the trash, nothing was thrown away")
}

/// Removes the file, and the folders that are empty without it.
fn remove(root: &Path, path: &Path) -> Result<()> {
    match fs::remove_file(root.join(path)) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    }
    let folders = path.ancestors().skip(1);
    for folder in folders.filter(|folder| !folder.as_os_str().is_empty()) {
        match fs::remove_dir(root.join(folder)) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => break,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Makes the place of the file at `path` free for git, which would delete whatever is there. An empty folder is
/// removed. It is refused when the folder has something in it, and when a folder above has become a file.
fn make_way_for(root: &Path, path: &Path) -> Result<()> {
    let mut above = PathBuf::new();
    for name in path.parent().into_iter().flatten() {
        above.push(name);
        match fs::symlink_metadata(root.join(&above)) {
            Ok(there) if there.is_dir() => {}
            Ok(_) => bail!(refused(format!("{} is in the way", above.display()))),
            // git makes it with all that is below.
            Err(_) => return Ok(()),
        }
    }
    let place = root.join(path);
    if place.is_dir() && !place.is_symlink() {
        fs::remove_dir(place)
            .map_err(|_| refused("a folder with files is in its place"))?;
    }
    Ok(())
}
