//! The repository that a folder is in, opened by libgit2, and where git keeps what it knows of it.

use std::path::{Path, PathBuf};

use anyhow::Context;
use fs::{Depth, without_links};
use git2::{ErrorCode, Repository, RepositoryOpenFlags};

use crate::Error;

/// The repository a folder is in, with the paths its files have from there.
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
    /// The repository that `workspace` is in, `None` when git finds none there. One without a working
    /// folder is none either, it has no files that could differ.
    ///
    /// # Errors
    ///
    /// Fails when the repository cannot be opened.
    pub fn find(workspace: &Path) -> Result<Option<Self>, Error> {
        // `Repository::discover` forgets the folder of a `.git` file that names another.
        let opened = Repository::open_ext(
            workspace,
            RepositoryOpenFlags::CROSS_FS,
            &[] as &[&Path],
        );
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
        Ok(Some(Self {
            workspace: workspace.to_path_buf(),
            inside,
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
    pub(crate) fn path_in_git(&self, path: &Path) -> anyhow::Result<PathBuf> {
        if let Some(inside) = &self.inside
            && let Ok(path) = path.strip_prefix(&self.workspace)
        {
            return Ok(inside.join(path));
        }
        Ok(path.strip_prefix(&self.root)?.to_path_buf())
    }

    /// The folder of git itself and the one with its branches, which a worktree has elsewhere. Without
    /// links.
    pub(crate) fn git_folders(&self) -> (PathBuf, PathBuf) {
        let (own, common) = (self.repo.path(), self.repo.commondir());
        (without_links(own), without_links(common))
    }

    /// The folders where git has its commits, its branches, what is staged and what it ignores, but for
    /// those that a watch of the workspace covers.
    pub(crate) fn git_folders_outside(&self) -> Vec<(PathBuf, Depth)> {
        let workspace = without_links(&self.workspace);
        let (own, common) = self.git_folders();
        let mut folders = vec![
            (common.join("refs"), Depth::All),
            (common.join("info"), Depth::Files),
            // What there is of worktrees, which others make and remove too.
            (common.join("worktrees"), Depth::All),
            (own.clone(), Depth::Files),
        ];
        if common != own {
            folders.push((common, Depth::Files));
        }
        folders.retain(|(folder, _)| !folder.starts_with(&workspace));
        folders
    }
}
