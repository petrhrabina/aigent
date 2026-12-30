//! The worktrees by git and the database.

use std::collections::HashMap;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use db::Database;
use events::Sender;
use futures::channel::mpsc::UnboundedReceiver;
use process::Environment;
use project::ProjectId;
use root::Roots;
use rpc::RpcError;
use workspace::Store as _;

use crate::repository::{self, Found, Head};
use crate::watch::Watch;
use crate::{
    Error, Folder, Loss, LostFile, New, Store, Worktree, WorktreeId, table,
};

/// Where worktrees are in the main folder. Claude Code has its own there too.
const PLACE: &str = ".claude/worktrees";

/// Who works in the folders of worktrees and has to leave one before it is removed.
pub trait Tenant: Send + Sync {
    /// Why the worktree over `cwd` cannot be removed now, in a sentence without its full stop. `None` when
    /// it can be.
    fn objection(&self, cwd: &Path) -> Option<String>;

    /// Ends what works in `cwd`. Says whether something stays that belongs to the project by the folder.
    fn leave(&self, cwd: &Path) -> bool;
}

/// Those of the person who runs the application. Copies are the same ones.
#[derive(Clone)]
pub struct LocalStore {
    database: Database,
    projects: project::LocalStore,
    workspaces: workspace::LocalStore,
    roots: Roots,
    environment: Environment,
    changed: Sender<PathBuf>,
    tenants: Arc<Mutex<Vec<Weak<dyn Tenant>>>>,
}

impl LocalStore {
    /// Hears from the proxies of `roots` when something has changed. The hooks of repositories run in
    /// `environment`.
    #[must_use]
    pub fn new(
        database: Database,
        projects: project::LocalStore,
        workspaces: workspace::LocalStore,
        roots: Roots,
        environment: Environment,
    ) -> Self {
        let changed = Sender::default();
        let sender = changed.clone();
        roots.listen(move |cwd, _| Watch::new(cwd.to_path_buf(), sender.clone()));
        Self {
            database,
            projects,
            workspaces,
            roots,
            environment,
            changed,
            tenants: Arc::default(),
        }
    }

    /// Asks `tenant` before each removal, as long as it is there.
    pub fn let_to(&self, tenant: Weak<dyn Tenant>) {
        self.tenants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(tenant);
    }

    /// The one with this id, of the workspace over `main`.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is none, and those of [`Store::list`].
    pub fn find(&self, main: &Path, id: &WorktreeId) -> Result<Worktree, Error> {
        let mut all = self.list(main)?.into_iter();
        let found = all.find(|it| it.id == *id);
        found.ok_or_else(|| Error::Unknown(id.clone()))
    }

    /// What is known of the folders of the workspace over `main`, also of those that are gone.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] when it cannot be read.
    pub fn folders(&self, main: &Path) -> Result<Vec<Folder>, Error> {
        Ok(self.database.read(|it| table::list(it, main))?)
    }

    /// Remembers the folder of a worktree that somebody has made elsewhere, for the time when it is gone.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] when it cannot be written.
    pub fn keep(&self, cwd: &Path, main: &Path) -> Result<(), Error> {
        let (cwd, main) = (cwd.to_path_buf(), main.to_path_buf());
        self.write(move |it| table::keep(it, &cwd, &main))
    }

    fn write(
        &self,
        write: impl FnOnce(&rusqlite::Transaction) -> rusqlite::Result<usize>
        + Send
        + 'static,
    ) -> Result<(), Error> {
        self.database.write(move |it| {
            write(it)?;
            Ok(())
        })
    }

    fn set(&self, folder: Folder) -> Result<(), Error> {
        self.write(move |it| table::set(it, &folder))
    }

    fn forget(&self, cwd: &Path) -> Result<(), Error> {
        let cwd = cwd.to_path_buf();
        self.write(move |it| table::forget(it, &cwd))
    }

    fn tenants(&self) -> Vec<Arc<dyn Tenant>> {
        let tenants = self.tenants.lock().unwrap_or_else(PoisonError::into_inner);
        tenants.iter().filter_map(Weak::upgrade).collect()
    }

    /// Whoever works there would lose their folder, and the user what they are paid for.
    fn ask_tenants(&self, cwd: &Path) -> Result<(), Error> {
        let objection = self.tenants().iter().find_map(|it| it.objection(cwd));
        objection.map_or(Ok(()), |why| Err(Error::Used(why)))
    }

    fn loss_of(&self, main: &Path, cwd: &Path) -> Result<Loss, Error> {
        let mut workspaces = self.workspaces.list()?.into_iter();
        if let Some(inner) = workspaces.find(|it| it.cwd.starts_with(cwd)) {
            return Err(Error::Workspace(inner.name));
        }
        let known = repository::loss(main, cwd);
        Ok(known
            .map(loss)
            .map_err(told("The worktree cannot be read"))?)
    }
}

impl Store for LocalStore {
    fn changed(&self) -> UnboundedReceiver<PathBuf> {
        self.changed.subscribe()
    }

    fn list(&self, main: &Path) -> Result<Vec<Worktree>, Error> {
        // The window says elsewhere that the folder is gone.
        if !main.is_dir() {
            return Ok(Vec::new());
        }
        let found = repository::list(main);
        let found = found.map_err(told("The worktrees cannot be read"))?;
        let folders = self.folders(main)?.into_iter();
        let mut projects: HashMap<_, _> =
            folders.map(|it| (it.cwd, it.project)).collect();
        let worktrees = found.into_iter().map(|found| {
            let project = projects.remove(&found.path).flatten();
            worktree(found, project)
        });
        Ok(worktrees.collect())
    }

    fn add(&self, new: &New) -> Result<Worktree, Error> {
        let branch = new.branch.trim();
        if branch.is_empty() {
            return Err(Error::NoName);
        }
        let main = self.projects.find(&new.project)?.main;
        let path = place_for(&main, new, branch)?;

        let what = "The worktree was not added";
        if new.folder.is_none() {
            // Else each file of it would be a new one of the main folder.
            repository::ignore(&main, &main.join(PLACE)).map_err(told(what))?;
        }
        // Before git makes it: the watch of the repository shows it while the hooks still run.
        let known = self.folders(&main)?.into_iter();
        let before = known.into_iter().find(|it| it.cwd == path);
        self.set(Folder {
            cwd: path.clone(),
            main: main.clone(),
            project: Some(new.project.clone()),
        })?;
        let from = new.from.as_deref().map(str::trim);
        let made = repository::add(
            &main,
            repository::New {
                branch,
                from: from.filter(|from| !from.is_empty()),
                path: &path,
            },
            &self.environment,
        );
        if let Err(error) = made {
            match before {
                Some(folder) => self.set(folder)?,
                None => self.forget(&path)?,
            }
            return Err(told(what)(error).into());
        }
        // A hook can remove worktrees too.
        self.find(&main, &id_of(&path))
    }

    fn assign(
        &self,
        main: &Path,
        id: &WorktreeId,
        project: Option<&ProjectId>,
    ) -> Result<(), Error> {
        let worktree = self.find(main, id)?;
        if let Some(project) = project
            && self.projects.find(project)?.main != main
        {
            return Err(Error::Elsewhere);
        }
        self.set(Folder {
            cwd: worktree.cwd,
            main: main.to_path_buf(),
            project: project.cloned(),
        })?;
        self.changed.send(&main.to_path_buf());
        Ok(())
    }

    fn loss(&self, main: &Path, id: &WorktreeId) -> Result<Loss, Error> {
        let worktree = self.find(main, id)?;
        self.ask_tenants(&worktree.cwd)?;
        self.loss_of(main, &worktree.cwd)
    }

    fn remove(
        &self,
        main: &Path,
        id: &WorktreeId,
        wanted: &Loss,
        with_branch: bool,
    ) -> Result<(), Error> {
        let cwd = self.find(main, id)?.cwd;
        // Before anything ends: what is refused is to leave all as it was.
        self.ask_tenants(&cwd)?;
        let now = self.loss_of(main, &cwd)?;
        let is_same = now.files == wanted.files
            && now.commits == wanted.commits
            && now.branch == wanted.branch;
        if !is_same {
            return Err(Error::Changed);
        }
        let mut is_remembered = false;
        for tenant in self.tenants() {
            is_remembered |= tenant.leave(&cwd);
        }
        self.roots.close(&cwd);
        let agreed = agreed(wanted);
        repository::remove(main, &cwd, &agreed, with_branch, &self.environment)
            .map_err(told("The worktree was not removed"))?;
        // The row is for the threads that ran there.
        if !is_remembered {
            self.forget(&cwd)?;
        }
        Ok(())
    }
}

fn id_of(path: &Path) -> WorktreeId {
    WorktreeId::new(path.to_string_lossy())
}

fn worktree(found: Found, project: Option<ProjectId>) -> Worktree {
    let folder = found.path.file_name().unwrap_or(found.path.as_os_str());
    let folder = folder.to_string_lossy().into_owned();
    let (name, branch) = match found.head {
        Head::Branch(branch) => (branch.clone(), branch),
        Head::Commit(id) => (folder, id.chars().take(7).collect()),
    };
    Worktree {
        id: id_of(&found.path),
        project,
        name,
        branch,
        missing: found.is_missing,
        locked: found.locked,
        cwd: found.path,
    }
}

/// What git has refused is said in its words, `what` is said of a failure.
fn told(what: &str) -> impl Fn(RpcError) -> git::Error + '_ {
    move |error| git::Error::of_answer(what, root::Error::Refused(error))
}

fn loss(known: repository::Loss) -> Loss {
    let files = known.files.into_iter();
    Loss {
        branch: known.branch,
        files: files
            .map(|(path, modified)| LostFile { path, modified })
            .collect(),
        ignored: known.ignored,
        commits: known.commits,
    }
}

fn agreed(loss: &Loss) -> repository::Loss {
    let files = loss.files.iter();
    repository::Loss {
        branch: loss.branch.clone(),
        files: files.map(|it| (it.path.clone(), it.modified)).collect(),
        ignored: loss.ignored.clone(),
        commits: loss.commits.clone(),
    }
}

/// The full path of the folder for a new worktree. The folders above it are made, so that the path is
/// the one that git will know.
fn place_for(main: &Path, new: &New, branch: &str) -> Result<PathBuf, Error> {
    let wanted = match &new.folder {
        Some(folder) => match (folder.strip_prefix("~"), env::home_dir()) {
            (Ok(rest), Some(home)) => home.join(rest),
            _ => main.join(folder),
        },
        // A branch in a folder of branches has one folder too.
        None => main.join(PLACE).join(branch.replace('/', "-")),
    };
    let (Some(above), Some(name)) = (wanted.parent(), wanted.file_name()) else {
        return Err(Error::Place(wanted));
    };
    let made = fs::create_dir_all(above).and_then(|()| fs::canonicalize(above));
    let made = made.map_err(|source| Error::Folder {
        folder: above.to_path_buf(),
        source: Arc::new(source),
    })?;
    Ok(made.join(name))
}
