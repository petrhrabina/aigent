//! What the text of a file has against the last commit: a patch for the window to show, and the
//! changed lines for the margin of the editor. Both come from the same comparison.
//!
//! The two sides are put into two indexes in memory and libgit2 compares those. So a text that was
//! not saved, a link, a new file and one of another mode all go the same way, and nothing is written
//! to the repository.

use std::{
    io::{self, Write as _},
    os::unix::{
        ffi::{OsStrExt as _, OsStringExt as _},
        fs::PermissionsExt as _,
    },
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use buffer::OpenFiles;
use floem_rope::Rope;
use git2::{
    Diff, DiffFindOptions, DiffOptions, ErrorCode, FileMode, Index, IndexEntry,
    IndexTime, Oid, Repository, Tree,
};

use crate::read::ChangedFile;
use crate::repository::WorkspaceRepository;
use crate::{ChangeKind, LeftOut, LineChange, Patch, PatchFile};

const MB: usize = 1024 * 1024;

/// A larger file is not compared.
const LARGEST: usize = 20 * MB;

/// Up to here the patch of a file has the whole file around the changes, so all of it can be
/// unfolded. That of a larger one has only a few lines.
const WHOLE: usize = 2 * MB;

/// The patch of one file has at most this, and that of all files together too.
const LONGEST: usize = 10 * MB;

/// The lines around a change where the whole file is too much.
const FEW: u32 = 3;

/// One side of a file, as a tree of git has it.
type Side = (Oid, FileMode);

/// Why a file is not in the patch.
type Reason = String;

/// The patch of the file at `only`, or of all in `known`. A file that is not in `known` is compared
/// too: it can be open with a text that was not saved. The paths in the patch are from `workspace`.
pub(crate) fn patch(
    workspace: &Path,
    known: &[ChangedFile],
    only: Option<&Path>,
    open: &OpenFiles,
) -> Result<Patch> {
    let files = WorkspaceRepository::of(workspace)?;
    let comparison = Comparison::new(&files)?;
    let wanted = match only {
        None => known.to_vec(),
        Some(path) => vec![changed(known, path)],
    };

    // For a reader a name that is no text is only one more thing to show.
    let from = |path: &Path| {
        path_from(workspace, path)
            .unwrap_or_else(|| path.to_string_lossy().into_owned())
    };
    let mut answer = Patch::default();
    let (mut before, mut after) = (Index::new()?, Index::new()?);
    for file in &wanted {
        match comparison.sides(file, open.text(&file.path).as_ref())? {
            Ok(Sides { old, new }) => {
                put(&mut before, old)?;
                put(&mut after, new)?;
            }
            Err(reason) => answer.left_out.push(LeftOut {
                path: from(&file.path),
                reason,
            }),
        }
    }

    let is_one = only.is_some();
    let whole = comparison.diff(&before, &after, u32::MAX / 2, is_one)?;
    let mut narrow = None;
    for index in 0..whole.deltas().len() {
        let mut text = printed(&whole, index, WHOLE)?;
        if text.is_none() {
            let narrow = match &mut narrow {
                Some(narrow) => narrow,
                none => none.insert(comparison.diff(&before, &after, FEW, is_one)?),
            };
            text = printed(narrow, index, LONGEST)?;
        }
        let delta = whole.get_delta(index).context("A change is gone")?;
        let path = delta.new_file().path().or(delta.old_file().path());
        let name = path.context("A change has no path")?;
        let path = from(&files.path_of(name));
        match text {
            Some(text) if answer.text.len() + text.len() <= LONGEST => {
                answer.text.push_str(&text);
                answer.files.push(PatchFile {
                    name: name.to_string_lossy().into_owned(),
                    path,
                });
            }
            _ => answer.left_out.push(LeftOut {
                path,
                reason: "its changes are too long to be shown".to_string(),
            }),
        }
    }
    Ok(answer)
}

/// The lines of the file at `path` that the last commit does not have so, in `text` when it is open and
/// else on the disk. `None` where git does not know of the file. A file that the commit does not have has
/// none: it is all new, and a mark at every line would say nothing.
pub(crate) fn line_changes(
    workspace: &Path,
    known: &[ChangedFile],
    path: &Path,
    text: Option<&Rope>,
) -> Result<Option<Vec<LineChange>>> {
    let Some(files) = WorkspaceRepository::find(workspace)? else {
        return Ok(None);
    };
    let Ok(in_git) = files.path_in_git(path) else {
        return Ok(None);
    };
    let comparison = Comparison::new(&files)?;
    let sides = comparison.sides(&changed(known, path), text)?;
    let Ok(Sides {
        old: Some(old),
        new: Some(new),
    }) = sides
    else {
        let is_ignored = files.repo.is_path_ignored(&in_git)?;
        return Ok((!is_ignored).then(Vec::new));
    };
    let (mut before, mut after) = (Index::new()?, Index::new()?);
    put(&mut before, Some(old))?;
    put(&mut after, Some(new))?;
    let diff = comparison.diff(&before, &after, 0, true)?;
    let mut changes = Vec::new();
    for index in 0..diff.deltas().len() {
        let Some(compared) = git2::Patch::from_diff(&diff, index)? else {
            continue;
        };
        for hunk in 0..compared.num_hunks() {
            let (hunk, _) = compared.hunk(hunk)?;
            let (start, count) = (hunk.new_start(), hunk.new_lines());
            changes.push(LineChange {
                // git counts from one, and of a hunk without lines it says the one before it.
                start: (if count == 0 { start } else { start - 1 }) as usize,
                count: count as usize,
                removed: hunk.old_lines() as usize,
            });
        }
    }
    Ok(Some(changes))
}

/// What is known of the change of the file at `path`.
fn changed(known: &[ChangedFile], path: &Path) -> ChangedFile {
    let known = known.iter().find(|file| file.path == path);
    known
        .cloned()
        .unwrap_or_else(|| ChangedFile::new(path, ChangeKind::Modified))
}

/// The path of a file from `cwd`. A repository can begin above `cwd`, so that can lead through
/// `..`. `None` for a name that is no text.
pub(crate) fn path_from(cwd: &Path, path: &Path) -> Option<String> {
    let relative = cwd
        .ancestors()
        .enumerate()
        .find_map(|(up, above)| {
            let rest = path.strip_prefix(above).ok()?;
            let ups = std::iter::repeat_n("..", up);
            Some(ups.collect::<PathBuf>().join(rest))
        })
        .unwrap_or_else(|| path.to_path_buf());
    Some(relative.to_str()?.to_string())
}

/// The two sides of one file, with its path on each. The path is another one after a rename.
struct Sides {
    old: Option<(PathBuf, Side)>,
    new: Option<(PathBuf, Side)>,
}

struct Comparison<'a> {
    files: &'a WorkspaceRepository,
    /// `None` before the first commit.
    head: Option<Tree<'a>>,
}

impl<'a> Comparison<'a> {
    fn new(files: &'a WorkspaceRepository) -> Result<Self> {
        let repo = &files.repo;
        // What is written from now on stays in the memory: it goes before the files of git, which
        // have the priorities 1 and 2.
        repo.odb()?.add_new_mempack_backend(1000)?;
        let head = match repo.head().and_then(|head| head.peel_to_tree()) {
            Ok(tree) => Some(tree),
            Err(error)
                if matches!(
                    error.code(),
                    ErrorCode::NotFound | ErrorCode::UnbornBranch
                ) =>
            {
                None
            }
            Err(error) => return Err(error).context("The last commit"),
        };
        Ok(Self { files, head })
    }

    fn repo(&self) -> &Repository {
        &self.files.repo
    }

    fn sides(
        &self,
        file: &ChangedFile,
        text: Option<&Rope>,
    ) -> Result<std::result::Result<Sides, Reason>> {
        let path = self.files.path_in_git(&file.path)?;
        let old_path = match &file.old_path {
            Some(old) => self.files.path_in_git(old)?,
            None => path.clone(),
        };
        let old = self.committed(&old_path)?;
        if let Some((id, FileMode::Blob | FileMode::BlobExecutable)) = old {
            let (length, _) = self.repo().odb()?.read_header(id)?;
            if let Some(reason) = too_large(length) {
                return Ok(Err(reason));
            }
        }
        let new = match self.present(&path, &file.path, text)? {
            Ok(new) => new,
            Err(reason) => return Ok(Err(reason)),
        };
        if let (Some((_, FileMode::Commit)), true) = (new, new == old) {
            let reason = "it is a repository of its own, with changes in it";
            return Ok(Err(reason.to_string()));
        }
        Ok(Ok(Sides {
            old: old.map(|side| (old_path, side)),
            new: new.map(|side| (path, side)),
        }))
    }

    /// The file in the last commit.
    fn committed(&self, path: &Path) -> Result<Option<Side>> {
        let Some(head) = &self.head else {
            return Ok(None);
        };
        match head.get_path(path) {
            Ok(entry) => {
                #[expect(
                    clippy::unreadable_literal,
                    reason = "git writes a mode as six digits"
                )]
                let mode = match entry.filemode() {
                    0o120000 => FileMode::Link,
                    0o160000 => FileMode::Commit,
                    0o100755 => FileMode::BlobExecutable,
                    // A folder of the commit in the place of the file is another change.
                    0o040000 => return Ok(None),
                    _ => FileMode::Blob,
                };
                Ok(Some((entry.id(), mode)))
            }
            Err(error) if error.code() == ErrorCode::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// The file as it is now: `text` when it is open, or else that of the disk.
    fn present(
        &self,
        path: &Path,
        file: &Path,
        text: Option<&Rope>,
    ) -> Result<std::result::Result<Option<Side>, Reason>> {
        let found = match file.symlink_metadata() {
            Ok(found) => Some(found),
            Err(error) if is_absent(&error) => None,
            Err(error) => return Err(error.into()),
        };
        if let Some(found) = &found
            && found.is_symlink()
        {
            let target = fs::read_link(file)?;
            let id = self.repo().blob(target.as_os_str().as_bytes())?;
            return Ok(Ok(Some((id, FileMode::Link))));
        }
        if found.as_ref().is_some_and(fs::Metadata::is_dir) {
            return Ok(match Repository::open(file) {
                Ok(own) => match own.head().map(|head| head.target()) {
                    Ok(Some(id)) => Ok(Some((id, FileMode::Commit))),
                    _ => Err("it is a repository of its own".to_string()),
                },
                // The file is gone and there is a folder now.
                Err(_) => Ok(None),
            });
        }
        let is_executable = found
            .as_ref()
            .is_some_and(|found| found.permissions().mode() & 0o111 != 0);
        let mode = if is_executable {
            FileMode::BlobExecutable
        } else {
            FileMode::Blob
        };
        let id = match (text, found) {
            (Some(text), found) => {
                // The text of a file that is gone is nowhere else, but the change is that it is gone.
                if found.is_none() {
                    return Ok(Ok(None));
                }
                if let Some(reason) = too_large(text.len()) {
                    return Ok(Err(reason));
                }
                self.cleaned(path, text.iter_chunks(..).map(str::as_bytes))?
            }
            (None, Some(found)) => {
                let length = usize::try_from(found.len()).unwrap_or(usize::MAX);
                if let Some(reason) = too_large(length) {
                    return Ok(Err(reason));
                }
                let bytes = fs::read(file)
                    .with_context(|| format!("{} cannot be read", path.display()))?;
                self.cleaned(path, [bytes.as_slice()].into_iter())?
            }
            (None, None) => return Ok(Ok(None)),
        };
        Ok(Ok(Some((id, mode))))
    }

    /// The text as git would commit it: with the line breaks that the settings of the repository
    /// say for the file.
    fn cleaned<'t>(
        &self,
        path: &Path,
        text: impl Iterator<Item = &'t [u8]>,
    ) -> Result<Oid> {
        let mut writer = self.repo().blob_writer(Some(path))?;
        for part in text {
            writer.write_all(part)?;
        }
        Ok(writer.commit()?)
    }

    /// `is_one` when the sides are of one file: it is the same one however little it has in common.
    fn diff(
        &self,
        before: &Index,
        after: &Index,
        context: u32,
        is_one: bool,
    ) -> Result<Diff<'_>> {
        let mut options = DiffOptions::new();
        options
            .context_lines(context)
            .interhunk_lines(0)
            .max_size(i64::try_from(LARGEST).unwrap_or(i64::MAX))
            // The settings of the user can have others, which no reader of patches knows.
            .old_prefix("a")
            .new_prefix("b");
        let mut diff =
            self.repo()
                .diff_index_to_index(before, after, Some(&mut options))?;
        let mut moved = DiffFindOptions::new();
        moved.renames(true);
        if is_one {
            moved.rename_threshold(1);
        }
        diff.find_similar(Some(&mut moved))?;
        Ok(diff)
    }
}

fn too_large(length: usize) -> Option<Reason> {
    (length > LARGEST).then(|| {
        let (has, limit) = (length.div_ceil(MB), LARGEST / MB);
        format!("it has {has} MB and files over {limit} MB are not compared")
    })
}

/// There is no such file, or a file is in the place of a folder above it.
fn is_absent(error: &io::Error) -> bool {
    use io::ErrorKind::{NotADirectory, NotFound};
    [NotFound, NotADirectory].contains(&error.kind())
}

/// Adds the side of a file to an index in memory. Of such an entry only the path, the mode and the text count,
/// the rest is what git knows of a file on the disk.
fn put(index: &mut Index, side: Option<(PathBuf, Side)>) -> Result<()> {
    if let Some((path, (id, mode))) = side {
        let never = IndexTime::new(0, 0);
        index.add(&IndexEntry {
            path: path.into_os_string().into_vec(),
            mode: mode.into(),
            id,
            ctime: never,
            mtime: never,
            file_size: 0,
            ino: 0,
            dev: 0,
            gid: 0,
            uid: 0,
            flags: 0,
            flags_extended: 0,
        })?;
    }
    Ok(())
}

/// The patch of one file as text, `None` when it is longer than `limit`.
fn printed(diff: &Diff, index: usize, limit: usize) -> Result<Option<String>> {
    let Some(mut patch) = git2::Patch::from_diff(diff, index)? else {
        return Ok(Some(String::new()));
    };
    if patch.size(true, true, true) > limit {
        return Ok(None);
    }
    let mut text = Vec::new();
    patch.print(&mut |_, _, line| {
        if let sign @ ('+' | '-' | ' ') = line.origin() {
            text.push(sign as u8);
        }
        text.extend(line.content());
        true
    })?;
    // A text in another encoding is shown as far as it can be read.
    Ok(Some(String::from_utf8_lossy(&text).into_owned()))
}
