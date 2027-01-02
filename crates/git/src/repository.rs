//! The repository that a folder is in, opened by libgit2, and where git keeps what it knows of it.

use std::path::{Path, PathBuf};

use anyhow::Context;
use fs::{Depth, without_links};
use git2::{ErrorCode, Repository, RepositoryOpenFlags};

use crate::Error;

/// The repository a folder is in, with the paths its files have from there.
pub struct WorkspaceRepository {
    /// The repository for libgit2.
    pub repo: Repository,
    /// The top folder of its files. It is named through the workspace when that lies under it by its own
    /// path, so a link on the way there stays in the name.
    pub root: PathBuf,
    workspace: PathBuf,
    /// How git names the workspace: its path from the top folder, empty for that one. `None` where the settings
    /// of the repository say that its files are elsewhere.
    prefix: Option<PathBuf>,
}

impl WorkspaceRepository {
    /// The repository that `workspace` is in, `None` when git finds none there. One without a working
    /// folder is none either, it has no files that could differ.
    ///
    /// # Errors
    ///
    /// Fails when the repository cannot be opened.
    pub fn find(workspace: &Path) -> Result<Option<Self>, Error> {
        // A search by `Repository::discover` would lose which folder a `.git` file is of. The list would have
        // the folders above which not to look.
        let flags = RepositoryOpenFlags::CROSS_FS;
        let opened = Repository::open_ext(workspace, flags, [""; 0]);
        let repo = match opened {
            Ok(repo) => repo,
            Err(error) if error.code() == ErrorCode::NotFound => return Ok(None),
            Err(error) => {
                let folder = workspace.display();
                let what = format!("The repository of {folder} cannot be opened");
                return Err(Error::failed(what, error));
            }
        };
        let Some(root) = repo.workdir() else {
            return Ok(None);
        };
        let real_root = without_links(root);
        let named = |folder: &&Path| without_links(folder) == real_root;
        let own = workspace.ancestors().find(named);
        let root =
            own.map_or_else(|| root.components().collect(), Path::to_path_buf);
        let real = without_links(workspace);
        let prefix = real.strip_prefix(&real_root).ok();
        Ok(Some(Self {
            prefix: prefix.map(Path::to_path_buf),
            workspace: workspace.to_path_buf(),
            root,
            repo,
        }))
    }

    /// The same where there has to be one.
    pub(crate) fn of(workspace: &Path) -> anyhow::Result<Self> {
        Self::find(workspace)?.with_context(|| {
            format!("{} is in no git repository", workspace.display())
        })
    }

    /// The full path of a file by its name in git. What is in the workspace is named through it.
    pub(crate) fn path_of(&self, name: &Path) -> PathBuf {
        let prefix = self.prefix.as_ref();
        let (mut path, rest) = match prefix.map(|it| name.strip_prefix(it)) {
            Some(Ok(rest)) => (self.workspace.clone(), rest),
            _ => (self.root.clone(), name),
        };
        // git ends the name of a folder in a slash, which is not to stay.
        path.extend(rest);
        path
    }

    /// The name in git of the file with this full path, the opposite of [`Self::path_of`].
    pub(crate) fn path_in_git(&self, path: &Path) -> anyhow::Result<PathBuf> {
        match (&self.prefix, path.strip_prefix(&self.workspace)) {
            (Some(prefix), Ok(rest)) => Ok(prefix.join(rest)),
            _ => Ok(path.strip_prefix(&self.root)?.to_path_buf()),
        }
    }

    /// Where git keeps what is only of this folder, as HEAD and the index, and where what all worktrees share,
    /// as the branches. It is one folder in a repository without them. Both are without links.
    pub(crate) fn git_folders(&self) -> (PathBuf, PathBuf) {
        let [own, shared] =
            [self.repo.path(), self.repo.commondir()].map(without_links);
        (own, shared)
    }

    /// What a watch of the workspace does not see of the folders of git: the branches, what is ignored, the
    /// worktrees that others make and remove, and the files right in the folders, as HEAD and the index.
    pub(crate) fn git_folders_outside(&self) -> Vec<(PathBuf, Depth)> {
        let (own, shared) = self.git_folders();
        let workspace = without_links(&self.workspace);
        let in_shared = [
            ("refs", Depth::All),
            ("info", Depth::Files),
            ("worktrees", Depth::All),
        ];
        let mut all: Vec<_> = in_shared
            .map(|(name, depth)| (shared.join(name), depth))
            .into();
        let is_worktree = own != shared;
        all.push((own, Depth::Files));
        all.extend(is_worktree.then_some((shared, Depth::Files)));
        all.into_iter()
            .filter(|(folder, _)| !folder.starts_with(&workspace))
            .collect()
    }
}
