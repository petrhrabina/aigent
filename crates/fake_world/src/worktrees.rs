//! The made-up worktrees, without git.

use std::path::{Path, PathBuf};

use futures::channel::mpsc::UnboundedReceiver;
use project::ProjectId;
use workflow::State;
use worktree::{Error, Loss, LostFile, New, Store, Worktree, WorktreeId};

use crate::{Data, FakeWorld};

fn known<'a>(data: &'a Data, id: &WorktreeId) -> Result<&'a Worktree, Error> {
    let found = data.worktrees.iter().find(|it| it.id == *id);
    found.ok_or_else(|| Error::Unknown(id.clone()))
}

fn main_of(data: &Data, project: &ProjectId) -> Result<PathBuf, Error> {
    let found = data.projects.iter().find(|it| it.id == *project);
    let found = found.ok_or_else(|| project::Error::Unknown(project.clone()))?;
    Ok(found.main.clone())
}

fn refused(reason: impl Into<String>) -> Error {
    git::Error::refused(reason).into()
}

impl FakeWorld {
    /// Returns the folder of a worktree, threads belong to it by that.
    pub(crate) fn add_worktree_of_world(
        &self,
        project: &ProjectId,
        branch: &str,
        missing: bool,
    ) -> String {
        let mut data = self.data();
        let main = data
            .project(project)
            .map(|project| project.main.display().to_string());
        let main =
            main.unwrap_or_else(|error| panic!("the worktree {branch}: {error}"));
        let cwd = format!("{main}/.claude/worktrees/{branch}");
        data.branches
            .insert(PathBuf::from(&cwd), branch.to_string());
        let id = WorktreeId::new(data.new_id("worktree"));
        data.worktrees.push(Worktree {
            id,
            project: Some(project.clone()),
            name: branch.to_string(),
            branch: branch.to_string(),
            cwd: cwd.clone().into(),
            missing,
            locked: None,
        });
        cwd
    }

    /// As one that was made in a terminal: nobody has put it in a project.
    pub(crate) fn take_from_project(&self, cwd: &str) {
        for worktree in &mut self.data().worktrees {
            if worktree.cwd == Path::new(cwd) {
                worktree.project = None;
            }
        }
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
            main_of(&data, &new.project)?;
            if data.worktrees.iter().any(|other| other.branch == branch) {
                return Err(refused(format!(
                    "The branch {branch} already has a worktree"
                )));
            }
        }
        let cwd = self.add_worktree_of_world(&new.project, branch, false);
        let data = self.data();
        let made = data.worktrees.iter().find(|it| it.cwd == Path::new(&cwd));
        made.cloned()
            .ok_or_else(|| Error::Unknown(WorktreeId::new(cwd)))
    }

    fn assign(
        &self,
        main: &Path,
        id: &WorktreeId,
        project: Option<&ProjectId>,
    ) -> Result<(), Error> {
        let mut data = self.answer();
        known(&data, id)?;
        if let Some(project) = project
            && main_of(&data, project)? != main
        {
            return Err(Error::Elsewhere);
        }
        for worktree in &mut data.worktrees {
            if worktree.id == *id {
                worktree.project = project.cloned();
            }
        }
        self.worktrees_changed.send(&main.to_path_buf());
        Ok(())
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
        // Without the link the threads would fall to the workspace when the folder is gone.
        for (_, thread) in &mut data.threads {
            if thread.cwd == removed.cwd {
                thread.project.clone_from(&removed.project);
            }
        }
        // As the watch of the repository does.
        self.worktrees_changed.send(&main.to_path_buf());
        Ok(())
    }
}
