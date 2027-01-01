//! The made-up worktrees, without git.

use std::path::{Path, PathBuf};

use futures::channel::mpsc::UnboundedReceiver;
use workflow::State;
use worktree::{Error, Loss, LostFile, New, Store, Worktree, WorktreeId};

use crate::{Data, FakeWorld};

fn known<'a>(data: &'a Data, id: &WorktreeId) -> Result<&'a Worktree, Error> {
    let found = data.worktrees.iter().find(|it| it.id == *id);
    found.ok_or_else(|| Error::Unknown(id.clone()))
}

/// Where the worktrees are in the main folder.
const FOLDER: &str = "/.claude/worktrees/";

fn refused(reason: impl Into<String>) -> Error {
    git::Error::refused(reason).into()
}

impl FakeWorld {
    /// Returns the folder of the worktree, threads belong to it by that.
    pub(crate) fn add_worktree_of_world(
        &self,
        main: &str,
        branch: &str,
        missing: bool,
    ) -> String {
        let worktree = self.put_worktree(Path::new(main), branch, missing);
        worktree.cwd.display().to_string()
    }

    pub(crate) fn put_worktree(
        &self,
        main: &Path,
        branch: &str,
        missing: bool,
    ) -> Worktree {
        let cwd = format!("{}{FOLDER}{branch}", main.display());
        let worktree = Worktree {
            id: WorktreeId::new(&cwd),
            name: branch.to_string(),
            branch: branch.to_string(),
            cwd: cwd.into(),
            missing,
            locked: None,
        };
        let mut data = self.data();
        data.branches
            .insert(worktree.cwd.clone(), branch.to_string());
        data.worktrees.push(worktree.clone());
        worktree
    }

    /// Locks the worktree over the folder, as Claude Code does while its agent works there.
    pub fn lock_worktree(&self, cwd: &Path, reason: &str) {
        for worktree in &mut self.data().worktrees {
            if worktree.cwd == cwd {
                worktree.locked = Some(reason.to_string());
            }
        }
        self.worktrees_changed.send(&cwd.to_path_buf());
    }
}

impl Store for FakeWorld {
    fn changed(&self) -> UnboundedReceiver<PathBuf> {
        self.worktrees_changed.subscribe()
    }

    /// It tells of all its folders.
    fn watch(&self, _: Option<&Path>) {}

    fn list(&self, main: &Path) -> Result<Vec<Worktree>, Error> {
        let data = self.answer();
        let worktrees = data.worktrees.iter();
        Ok(worktrees
            .filter(|it| it.cwd.starts_with(main))
            .cloned()
            .collect())
    }

    /// Where it begins and where its folder is does not matter here, all are in one place.
    fn add(&self, new: &New) -> Result<Worktree, Error> {
        let branch = new.branch.trim();
        if branch.is_empty() {
            return Err(Error::NoName);
        }
        if branch.contains(char::is_whitespace) {
            return Err(refused("The name of a branch cannot have spaces"));
        }
        {
            let data = self.answer();
            if data.worktrees.iter().any(|other| other.branch == branch) {
                return Err(refused(format!(
                    "The branch {branch} already has a worktree"
                )));
            }
        }
        Ok(self.put_worktree(&new.main, branch, false))
    }

    fn main_of(&self, folder: &Path) -> Result<Option<PathBuf>, Error> {
        let data = self.answer();
        let mut worktrees = data.worktrees.iter();
        let is_there = worktrees.any(|it| it.cwd == folder && !it.missing);
        let folder = folder.to_string_lossy();
        let main = folder.split_once(FOLDER).filter(|_| is_there);
        Ok(main.map(|(main, _)| main.into()))
    }

    fn loss(&self, _: &Path, id: &WorktreeId) -> Result<Loss, Error> {
        let worktree = known(&self.answer(), id)?.clone();
        if let Some(reason) = &worktree.locked {
            return Err(refused(format!("The worktree is locked: {reason}")));
        }
        let data = self.answer();
        let mut runs = data.runs.iter();
        if runs.any(|run| {
            run.worktree.as_ref() == Some(id) && self.state(run) == State::Running
        }) {
            let why = "A workflow runs in the worktree, stop it first";
            return Err(Error::Used(why.into()));
        }
        drop(data);
        let branch = Some(worktree.branch);
        if worktree.missing {
            return Ok(Loss {
                branch,
                ..Loss::default()
            });
        }
        let files = self.documents.changes(&worktree.cwd).into_iter();
        Ok(Loss {
            branch,
            files: files
                .map(|change| LostFile {
                    path: change.path,
                    modified: Some(self.origin),
                })
                .collect(),
            ..Loss::default()
        })
    }

    fn remove(
        &self,
        main: &Path,
        id: &WorktreeId,
        agreed: &Loss,
        _: bool,
    ) -> Result<(), Error> {
        if self.loss(main, id)? != *agreed {
            return Err(Error::Changed);
        }
        let mut data = self.answer();
        let removed = known(&data, id)?.clone();
        data.worktrees.retain(|it| it.id != *id);
        for (workspace, _) in &mut data.workspaces {
            workspace.missing |= workspace.cwd == removed.cwd;
        }
        // As the watch of the repository does.
        self.worktrees_changed.send(&main.to_path_buf());
        Ok(())
    }
}
