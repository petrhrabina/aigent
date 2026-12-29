//! Projects and worktrees: git says what worktrees there are, the store which project each is in.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::{env, fs};

use domain::{
    Backend as _, BackendError, LostFile, NewWorktree, Project, ProjectId, Result,
    Thread, WorkspaceId, Worktree, WorktreeId, WorktreeLoss, checked_name,
    main_thread,
};
use proxy::worktrees::{self, Found, Head, Loss};
use rpc::RpcError;
use store::{ProjectRow, WorkspaceRow, WorktreeRow};

use crate::handle::NoAnswer;
use crate::{LocalBackend, cannot_read, git};

/// Where worktrees are in the main folder. Claude Code has its own there too.
const PLACE: &str = ".claude/worktrees";

/// The id of a worktree is its folder, so one that was made elsewhere needs no record.
fn id_of(path: &Path) -> WorktreeId {
    WorktreeId::new(path.to_string_lossy())
}

pub(crate) fn project(row: ProjectRow, workspace: &WorkspaceId) -> Project {
    Project {
        id: row.id,
        workspace: workspace.clone(),
        name: row.name,
        description: row.description,
        archived: row.archived,
    }
}

/// What git has refused is said in its words, `what` is said of a failure.
fn told(what: &str) -> impl Fn(RpcError) -> BackendError + '_ {
    move |error| git::not_changed(what, NoAnswer::Refused(error))
}

fn loss(known: Loss) -> WorktreeLoss {
    let files = known.files.into_iter();
    WorktreeLoss {
        branch: known.branch,
        files: files
            .map(|(path, modified)| LostFile { path, modified })
            .collect(),
        ignored: known.ignored,
        commits: known.commits,
    }
}

fn agreed(loss: &WorktreeLoss) -> Loss {
    let files = loss.files.iter();
    Loss {
        branch: loss.branch.clone(),
        files: files.map(|it| (it.path.clone(), it.modified)).collect(),
        ignored: loss.ignored.clone(),
        commits: loss.commits.clone(),
    }
}

/// The full path of the folder for a new worktree. The folders above it are made, so that the path is
/// the one that git will know.
fn place_for(main: &Path, new: &NewWorktree, branch: &str) -> Result<PathBuf> {
    let wanted = match &new.folder {
        Some(folder) => match (folder.strip_prefix("~"), env::home_dir()) {
            (Ok(rest), Some(home)) => home.join(rest),
            _ => main.join(folder),
        },
        // A branch in a folder of branches has one folder too.
        None => main.join(PLACE).join(branch.replace('/', "-")),
    };
    let refused =
        || BackendError::refused(format!("{} cannot be a folder", wanted.display()));
    let (Some(above), Some(name)) = (wanted.parent(), wanted.file_name()) else {
        return Err(refused());
    };
    let what = format!("The folder {}", above.display());
    let above = fs::create_dir_all(above).and_then(|()| fs::canonicalize(above));
    Ok(above.map_err(|error| cannot_read(&what, error))?.join(name))
}

impl LocalBackend {
    pub(crate) fn workspace_row(&self, id: &WorkspaceId) -> Result<WorkspaceRow> {
        let rows = self.store.workspaces()?;
        let row = rows.into_iter().find(|row| row.id == *id);
        row.ok_or_else(|| BackendError::not_found(format!("The workspace {id}")))
    }

    pub(crate) fn worktrees_of(&self, id: &WorkspaceId) -> Result<Vec<Worktree>> {
        let main = self.workspace_row(id)?.cwd;
        // The window says elsewhere that the folder is gone.
        if !main.is_dir() {
            return Ok(Vec::new());
        }
        let what = "The worktrees cannot be read";
        let found = worktrees::list(&main).map_err(told(what))?;
        let rows = self.store.worktree_folders(&main)?.into_iter();
        let mut projects: HashMap<_, _> =
            rows.map(|row| (row.cwd, row.project)).collect();
        let worktree = |found: Found| {
            let folder = found.path.file_name().unwrap_or(found.path.as_os_str());
            let folder = folder.to_string_lossy().into_owned();
            let (name, branch) = match found.head {
                Head::Branch(branch) => (branch.clone(), branch),
                Head::Commit(id) => (folder, id.chars().take(7).collect()),
            };
            Worktree {
                id: id_of(&found.path),
                project: projects.remove(&found.path).flatten(),
                name,
                branch,
                missing: found.is_missing,
                locked: found.locked,
                cwd: found.path,
            }
        };
        Ok(found.into_iter().map(worktree).collect())
    }

    /// The folder for a run in the project: its worktree, or the main one of the workspace.
    pub(crate) fn folder_of_run(
        &self,
        workspace: &WorkspaceId,
        project: &ProjectId,
        worktree: Option<&WorktreeId>,
    ) -> Result<PathBuf> {
        let main = self.workspace_row(workspace)?.cwd;
        let project = self.store.project(project)?;
        if project.main != main {
            return Err(BackendError::refused(
                "The project belongs to another workspace",
            ));
        }
        if project.archived {
            return Err(BackendError::refused("The project is archived"));
        }
        let Some(id) = worktree else {
            return Ok(main);
        };
        let mut all = self.worktrees_of(workspace)?.into_iter();
        let found = all
            .find(|it| it.id == *id)
            .ok_or_else(|| BackendError::not_found(format!("The worktree {id}")))?;
        if found.project != Some(project.id) {
            return Err(BackendError::refused(
                "The worktree belongs to another project",
            ));
        }
        Ok(found.cwd)
    }

    /// The worktree with its workspace. Two workspaces can be of one repository, then it is of the one
    /// that is shown.
    fn find_worktree(&self, id: &WorktreeId) -> Result<(WorkspaceRow, Worktree)> {
        let mut rows = self.store.workspaces()?;
        rows.sort_by_key(|row| !self.proxies.is_shown(&row.cwd));
        for row in rows {
            let all = match self.worktrees_of(&row.id) {
                Ok(all) => all,
                // The repository of another workspace is not what was asked for.
                Err(error) => {
                    tracing::debug!(%error, "the worktrees of a workspace");
                    continue;
                }
            };
            if let Some(found) = all.into_iter().find(|it| it.id == *id) {
                return Ok((row, found));
            }
        }
        Err(BackendError::not_found(format!("The worktree {id}")))
    }

    pub(crate) fn make_worktree(&self, new: &NewWorktree) -> Result<Worktree> {
        let branch = checked_name(&new.branch, "A worktree")?;
        let main = self.store.project(&new.project)?.main;
        let rows = self.store.workspaces()?;
        let workspace = rows.into_iter().find(|row| row.cwd == main);
        let workspace = workspace
            .ok_or_else(|| BackendError::not_found("The workspace of the project"))?
            .id;
        let path = place_for(&main, new, branch)?;

        let what = "The worktree was not added";
        if new.folder.is_none() {
            // Else each file of it would be a new one of the main folder.
            worktrees::ignore(&main, &main.join(PLACE)).map_err(told(what))?;
        }
        // Before git makes it: the watch of the repository shows it while the hooks still run.
        let rows = self.store.worktree_folders(&main)?;
        let before = rows.into_iter().find(|row| row.cwd == path);
        self.store.set_worktree_folder(&WorktreeRow {
            cwd: path.clone(),
            main: main.clone(),
            project: Some(new.project.clone()),
        })?;
        // The hooks need it.
        self.environment.wait();
        let from = new.from.as_deref().map(str::trim);
        let made = worktrees::add(
            &main,
            worktrees::New {
                branch,
                from: from.filter(|from| !from.is_empty()),
                path: &path,
            },
        );
        if let Err(error) = made {
            match before {
                Some(row) => self.store.set_worktree_folder(&row)?,
                None => self.store.forget_worktree_folder(&path)?,
            }
            return Err(told(what)(error));
        }
        let all = self.worktrees_of(&workspace)?;
        let made = all.into_iter().find(|it| it.cwd == path);
        // A hook can remove worktrees too.
        made.ok_or_else(|| BackendError::not_found("The new worktree"))
    }

    pub(crate) fn put_worktree(
        &self,
        id: &WorktreeId,
        project: Option<&domain::ProjectId>,
    ) -> Result<()> {
        let (row, worktree) = self.find_worktree(id)?;
        if let Some(project) = project
            && self.store.project(project)?.main != row.cwd
        {
            return Err(BackendError::refused(
                "The project is in another workspace than the worktree",
            ));
        }
        self.store.set_worktree_folder(&WorktreeRow {
            cwd: worktree.cwd,
            main: row.cwd,
            project: project.cloned(),
        })
    }

    pub(crate) fn loss_of_worktree(&self, id: &WorktreeId) -> Result<WorktreeLoss> {
        let (row, worktree) = self.find_worktree(id)?;
        self.refuse_running(id)?;
        self.loss_of(&row.cwd, &worktree.cwd)
    }

    /// The agents of a run would lose their folder, and the user what they are paid for.
    fn refuse_running(&self, id: &WorktreeId) -> Result<()> {
        let runs = self.busy_runs();
        match runs.iter().find(|it| it.worktree.as_ref() == Some(id)) {
            Some(run) => Err(BackendError::refused(format!(
                "The workflow {} runs in it, stop it first",
                run.name
            ))),
            None => Ok(()),
        }
    }

    fn loss_of(&self, main: &Path, cwd: &Path) -> Result<WorktreeLoss> {
        let rows = self.store.workspaces()?;
        if let Some(inner) = rows.iter().find(|row| row.cwd.starts_with(cwd)) {
            return Err(BackendError::refused(format!(
                "The workspace {} is in its folder, remove that from the list first",
                inner.name
            )));
        }
        let known = worktrees::loss(main, cwd);
        known.map(loss).map_err(told("The worktree cannot be read"))
    }

    pub(crate) fn delete_worktree(
        &self,
        id: &WorktreeId,
        wanted: &WorktreeLoss,
        with_branch: bool,
    ) -> Result<()> {
        let (row, worktree) = self.find_worktree(id)?;
        let (main, cwd) = (row.cwd, worktree.cwd);
        // Before anything ends: what is refused is to leave all as it was.
        self.refuse_running(id)?;
        let now = self.loss_of(&main, &cwd)?;
        let is_same = now.files == wanted.files
            && now.commits == wanted.commits
            && now.branch == wanted.branch;
        if !is_same {
            return Err(BackendError::refused(
                "The worktree has changed meanwhile, so nothing was removed",
            ));
        }
        let had_threads = match &self.threads {
            Some(threads) => threads.leave_folder(&cwd),
            None => false,
        };
        self.proxies
            .lock()
            .retain(|folder, _| !folder.starts_with(&cwd));
        self.environment.wait();
        worktrees::remove(&main, &cwd, &agreed(wanted), with_branch)
            .map_err(told("The worktree was not removed"))?;
        // The row is for the threads that ran there.
        if !had_threads {
            self.store.forget_worktree_folder(&cwd)?;
        }
        Ok(())
    }

    pub(crate) fn thread_of_worktree(&self, id: &WorktreeId) -> Result<Thread> {
        let threads = self.threads("thread of a worktree")?;
        let (row, worktree) = self.find_worktree(id)?;
        // Two clicks are to make one thread.
        let _one = self.making_thread.lock();
        let known = threads.list(&row.id, &row.cwd)?.items;
        if let Some(thread) = main_thread(&worktree, &known) {
            return Ok(thread.clone());
        }
        if worktree.missing {
            return Err(BackendError::refused(
                "The folder of the worktree is missing and it has no thread",
            ));
        }
        Ok(threads.create(&row.id, &worktree.cwd))
    }
}
