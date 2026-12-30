//! The pages over templates and schemas of the home folder and the records. A thread of its own reads the
//! files, hears of their changes and of those of the data, and tells who listens.

mod defaults;

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use db::{Changed, Database};
use fs::{Depth, Watch};
use futures::channel::mpsc::UnboundedReceiver;
use project::ProjectId;
use record::{Owner, Records};
use workspace::Store as _;
use workspace::WorkspaceId;

use crate::{
    Answers, Content, Error, Library, News, Page, Scope, Source, Templates,
};

/// Changes are gathered for this long: an editor saves a file in more steps, and an agent writes many
/// records at once.
const GATHERING: Duration = Duration::from_millis(100);

/// Where the files are. They need not be there.
#[derive(Clone, Debug)]
pub struct Folders {
    /// That with the templates of workspaces.
    pub pages: PathBuf,
    /// The name of the folder in `pages` with the templates of projects.
    pub of_projects: String,
    /// That with the schemas of records.
    pub schemas: PathBuf,
}

/// The pages of the person who runs the application.
pub struct LocalPages {
    projects: project::LocalStore,
    records: Records,
    /// The templates for each workspace, and those for each project.
    of_workspace: Library,
    of_project: Library,
    /// Set once the files were read for the first time.
    is_ready: Arc<OnceLock<()>>,
    wakes: Sender<Wake>,
    changed: events::Sender<News>,
}

/// What wakes the thread.
enum Wake {
    /// The files that have changed, none when the system does not know which.
    Files(Vec<PathBuf>),
    Views(Changed),
    /// Somebody listens to the news from now on.
    Heard,
    End,
}

impl Drop for LocalPages {
    fn drop(&mut self) {
        // The listener of the database has the other end too, so it would not close by itself.
        tell(&self.wakes, Wake::End);
    }
}

/// The thread is gone only when it has panicked, which is in the journal, or at the end.
fn tell(wakes: &Sender<Wake>, what: Wake) {
    if wakes.send(what).is_err() {
        tracing::debug!("nobody looks after the pages any more");
    }
}

/// The owner of the page, with the workspace of a project.
fn owner_of(
    workspaces: &workspace::LocalStore,
    projects: &project::LocalStore,
    scope: &Scope,
) -> Result<Owner, Error> {
    Ok(match scope {
        Scope::Workspace(workspace) => Owner {
            workspace: workspace.clone(),
            project: None,
        },
        Scope::Project(project) => {
            let main = projects.find(project)?.main;
            let mut rows = workspaces.list()?.into_iter();
            let row = rows.find(|row| row.cwd == main).ok_or(Error::NoWorkspace)?;
            Owner {
                workspace: row.id,
                project: Some(project.clone()),
            }
        }
    })
}

impl LocalPages {
    /// Reads nothing yet, a thread of its own does and the calls wait for it. When there are no pages,
    /// those that Aigent brings are written to the folder, once.
    ///
    /// # Errors
    ///
    /// [`Error::NoThread`] when the thread does not start.
    pub fn start(
        database: &Database,
        records: &Records,
        folders: Folders,
    ) -> Result<Arc<Self>, Error> {
        let (wakes, heard) = unbounded();
        let workspaces = workspace::LocalStore::new(database.clone());
        let projects = project::LocalStore::new(database.clone());
        let library = || {
            let (workspaces, projects) = (workspaces.clone(), projects.clone());
            let records = records.clone();
            Library::new(Templates::default(), move |scope| {
                let queries =
                    records.queries(owner_of(&workspaces, &projects, scope)?)?;
                Ok(Box::new(queries) as Box<dyn Answers>)
            })
        };
        let pages = Arc::new(Self {
            records: records.clone(),
            of_workspace: library(),
            of_project: library(),
            projects,
            is_ready: Arc::default(),
            wakes: wakes.clone(),
            changed: events::Sender::default(),
        });
        database.on_changed({
            let wakes = wakes.clone();
            move |change| tell(&wakes, Wake::Views(change.clone()))
        });
        let keeper = Keeper {
            pages: Arc::downgrade(&pages),
            database: database.clone(),
            folders,
            changed: pages.changed.clone(),
            wakes,
            problems: Problems::default(),
        };
        let is_ready = Ready(pages.is_ready.clone());
        thread::Builder::new()
            .name("pages".into())
            .spawn(move || keeper.run(&heard, is_ready))
            .map_err(|error| Error::NoThread(Arc::new(error)))?;
        Ok(pages)
    }

    fn library(&self, scope: &Scope) -> &Library {
        self.is_ready.wait();
        match scope {
            Scope::Workspace(_) => &self.of_workspace,
            Scope::Project(_) => &self.of_project,
        }
    }

    /// The page with the data of now, for who does not follow it.
    ///
    /// # Errors
    ///
    /// Those of [`Source::follow`].
    pub fn page(&self, scope: &Scope, id: &str) -> Result<Content, Error> {
        self.library(scope).page(scope, id)
    }

    /// The name of a project, for who writes of its pages.
    ///
    /// # Errors
    ///
    /// Fails when there is no such project or it cannot be read.
    pub fn project_name(&self, project: &ProjectId) -> Result<String, Error> {
        Ok(self.projects.find(project)?.name)
    }
}

impl Source for LocalPages {
    fn changed(&self) -> UnboundedReceiver<News> {
        let news = self.changed.subscribe();
        // It can be told what was wrong before.
        tell(&self.wakes, Wake::Heard);
        news
    }

    fn folder(&self, scope: &Scope, folder: &str) -> Result<Vec<Page>, Error> {
        self.library(scope).folder(scope, folder)
    }

    fn search(&self, scope: &Scope, query: &str) -> Result<Vec<Page>, Error> {
        self.library(scope).search(scope, query)
    }

    fn follow(&self, scope: &Scope, id: &str) -> Result<Content, Error> {
        self.library(scope).follow(scope, id)
    }
}

/// Lets those who wait for the first read go on, also when it panics.
struct Ready(Arc<OnceLock<()>>);

impl Drop for Ready {
    fn drop(&mut self) {
        self.0.get_or_init(|| ());
    }
}

/// What is wrong with the files as a whole, and what of it the user does not know yet.
#[derive(Default)]
struct Problems {
    of_schemas: Vec<Error>,
    of_templates: Vec<Error>,
    of_watch: Vec<Error>,
    of_defaults: Vec<Error>,
    untold: Vec<Error>,
    is_heard: bool,
}

impl Problems {
    /// Takes `now` in place of `known`. What was there already is no news.
    fn replace(known: &mut Vec<Error>, untold: &mut Vec<Error>, now: Vec<Error>) {
        untold.extend(
            now.iter()
                .filter(|it| !known.iter().any(|known| known.is_same(it)))
                .cloned(),
        );
        *known = now;
    }
}

/// What the thread has.
struct Keeper {
    /// The thread must not keep them alive.
    pages: Weak<LocalPages>,
    database: Database,
    folders: Folders,
    changed: events::Sender<News>,
    /// For the watch of the files.
    wakes: Sender<Wake>,
    problems: Problems,
}

impl Keeper {
    fn run(mut self, heard: &Receiver<Wake>, is_ready: Ready) {
        // Before the first read, so that no change is missed. It ends with the thread.
        let _watcher = match self.watch() {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                let error = Error::NotWatched(Arc::new(error));
                let problems = &mut self.problems;
                Problems::replace(
                    &mut problems.of_watch,
                    &mut problems.untold,
                    vec![error],
                );
                None
            }
        };
        {
            let Some(pages) = self.pages.upgrade() else {
                return;
            };
            let added = defaults::add(
                &self.database,
                &self.folders.pages,
                &self.folders.schemas,
            );
            let problems = &mut self.problems;
            Problems::replace(
                &mut problems.of_defaults,
                &mut problems.untold,
                added.err().into_iter().collect(),
            );
            self.read_schemas(&pages);
            self.read_templates(&pages);
        }
        drop(is_ready);

        while let Ok(first) = heard.recv() {
            let mut wakes = vec![first];
            let end = Instant::now() + GATHERING;
            while let Ok(next) = heard.recv_deadline(end) {
                wakes.push(next);
            }
            if wakes.iter().any(|it| matches!(it, Wake::End)) {
                return;
            }
            let Some(pages) = self.pages.upgrade() else {
                return;
            };
            self.take(&pages, wakes);
        }
    }

    fn watch(&self) -> io::Result<Watch> {
        let wakes = self.wakes.clone();
        let folders = [&self.folders.pages, &self.folders.schemas];
        let folders = folders.map(PathBuf::as_path);
        fs::watch(folders, Depth::All, move |paths| {
            tell(&wakes, Wake::Files(paths));
        })
    }

    fn take(&mut self, pages: &LocalPages, wakes: Vec<Wake>) {
        let (mut files, mut changes) = (Vec::new(), Vec::new());
        let mut is_all = false;
        for wake in wakes {
            match wake {
                Wake::Files(paths) if paths.is_empty() => is_all = true,
                Wake::Files(paths) => files.extend(paths),
                Wake::Views(change) => changes.push(change),
                Wake::Heard => self.problems.is_heard = true,
                Wake::End => {}
            }
        }
        let has_changed = |folder: &Path| {
            // The system gives the paths without links.
            let real = folder.canonicalize();
            let real = real.as_deref().unwrap_or(folder);
            let mut files = files.iter();
            is_all || files.any(|it| it.starts_with(real) || it.starts_with(folder))
        };
        let (schemas, templates) = (
            has_changed(&self.folders.schemas),
            has_changed(&self.folders.pages),
        );
        if schemas {
            // The database tells of the views, which is the next wake.
            self.read_schemas(pages);
        }
        if templates {
            self.read_templates(pages);
        }
        self.tell_of(pages, changes);
        if self.problems.is_heard && !self.problems.untold.is_empty() {
            let problems = std::mem::take(&mut self.problems.untold);
            self.changed.send(&News::Problems(problems));
        }
    }

    fn read_schemas(&mut self, pages: &LocalPages) {
        let now = match pages.records.load_schemas(&self.folders.schemas) {
            Ok(loaded) => loaded.problems,
            Err(error) => vec![error],
        };
        let now = now.into_iter().map(Error::from).collect();
        let problems = &mut self.problems;
        Problems::replace(&mut problems.of_schemas, &mut problems.untold, now);
    }

    fn read_templates(&mut self, pages: &LocalPages) {
        let of_projects = self.folders.of_projects.as_str();
        let own = Templates::read(&self.folders.pages, Some(of_projects));
        let inner = Templates::read(&self.folders.pages.join(of_projects), None);
        let mut has_list = false;
        let mut now = Vec::new();
        for (library, (templates, problems)) in
            [(&pages.of_workspace, own), (&pages.of_project, inner)]
        {
            now.extend(problems);
            let changed = library.set_templates(templates);
            has_list |= changed.has_list;
            self.tell_of_pages(changed.pages);
        }
        if has_list {
            self.changed.send(&News::List { workspace: None });
        }
        let problems = &mut self.problems;
        Problems::replace(&mut problems.of_templates, &mut problems.untold, now);
    }

    fn tell_of_pages(&self, changed: Vec<(Scope, String)>) {
        for (scope, id) in changed {
            self.changed.send(&News::Page { scope, id });
        }
    }

    /// The data have changed. Many changes of one workspace are one.
    fn tell_of(&self, pages: &LocalPages, changes: Vec<Changed>) {
        let mut gathered: Vec<(Option<WorkspaceId>, BTreeSet<String>)> = Vec::new();
        for change in changes {
            let workspace = change.workspace.map(WorkspaceId::new);
            let known = gathered.iter_mut().find(|(known, _)| *known == workspace);
            match known {
                Some((_, views)) => views.extend(change.views),
                None => gathered.push((workspace, change.views)),
            }
        }
        for (workspace, views) in gathered {
            // Whose a project is would be a read of the database. One of another workspace is only
            // asked for once more.
            let is_of = |scope: &Scope| match (scope, &workspace) {
                (Scope::Workspace(it), Some(workspace)) => it == workspace,
                _ => true,
            };
            let mut has_list = false;
            for library in [&pages.of_workspace, &pages.of_project] {
                let news = library.views_changed(&views, is_of);
                has_list |= news.has_list;
                self.tell_of_pages(news.pages);
            }
            if has_list {
                self.changed.send(&News::List { workspace });
            }
        }
    }
}
