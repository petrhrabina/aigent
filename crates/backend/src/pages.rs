//! The pages: templates and schemas of the home folder over the records of `store`. A thread of its own
//! reads the files, hears of their changes and of those of the data, and tells the window.

mod defaults;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use domain::{
    BackendError, BackendEvent, EventSender, Listing, Page, PageContent, PageScope,
    ProjectId, Result, WorkspaceId,
};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use pages::{Answers, Library, Templates};
use store::{Owner, Store, ViewsChanged};

/// Changes are gathered for this long: an editor saves a file in more steps, and an agent writes many
/// records at once.
const GATHERING: Duration = Duration::from_millis(100);

/// Where the files are. They need not be there.
#[derive(Clone, Debug)]
pub struct PageFolders {
    pub pages: PathBuf,
    /// The name of the folder in `pages` with the templates of projects.
    pub of_projects: String,
    pub schemas: PathBuf,
}

pub(crate) struct Pages {
    store: Store,
    /// The templates for each workspace, and those for each project.
    of_workspace: Library,
    of_project: Library,
    /// Set once the files were read for the first time.
    is_ready: Arc<OnceLock<()>>,
    news: Sender<News>,
}

/// What wakes the thread.
enum News {
    /// The files that have changed, none when the system does not know which.
    Files(Vec<PathBuf>),
    Views(ViewsChanged),
    /// Somebody listens to the events from now on.
    Heard,
    End,
}

impl Drop for Pages {
    fn drop(&mut self) {
        // The listener of the store has the other end too, so it would not close by itself.
        tell(&self.news, News::End);
    }
}

/// The thread is gone only when it has panicked, which is in the journal, or at the end.
fn tell(news: &Sender<News>, what: News) {
    if news.send(what).is_err() {
        tracing::debug!("nobody looks after the pages any more");
    }
}

/// The owner of the page, with the workspace of a project.
fn owner_of(store: &Store, scope: &PageScope) -> Result<Owner> {
    Ok(match scope {
        PageScope::Workspace(workspace) => Owner {
            workspace: workspace.clone(),
            project: None,
        },
        PageScope::Project(project) => {
            let main = store.project(project)?.main;
            let mut rows = store.workspaces()?.into_iter();
            let row = rows.find(|row| row.cwd == main).ok_or_else(|| {
                BackendError::not_found("The workspace of the project")
            })?;
            Owner {
                workspace: row.id,
                project: Some(project.clone()),
            }
        }
    })
}

impl Pages {
    /// Reads nothing yet, the thread does. The calls wait for it.
    pub fn start(
        store: &Store,
        folders: PageFolders,
        events: EventSender,
    ) -> Result<Arc<Self>> {
        let (news, heard) = unbounded();
        let library = || {
            let store = store.clone();
            Library::new(Templates::default(), move |scope| {
                let queries = store.queries(owner_of(&store, scope)?)?;
                Ok(Box::new(queries) as Box<dyn Answers>)
            })
        };
        let pages = Arc::new(Self {
            store: store.clone(),
            of_workspace: library(),
            of_project: library(),
            is_ready: Arc::default(),
            news: news.clone(),
        });
        store.on_views_changed({
            let news = news.clone();
            move |change| tell(&news, News::Views(change.clone()))
        });
        let keeper = Keeper {
            pages: Arc::downgrade(&pages),
            folders,
            events,
            news,
            problems: Problems::default(),
        };
        let is_ready = Ready(pages.is_ready.clone());
        thread::Builder::new()
            .name("pages".into())
            .spawn(move || keeper.run(&heard, is_ready))
            .map_err(|error| {
                BackendError::failed("The pages cannot be used", error)
            })?;
        Ok(pages)
    }

    /// The events have a listener, so it can be told what was wrong before.
    pub(crate) fn has_listener(&self) {
        tell(&self.news, News::Heard);
    }

    fn library(&self, scope: &PageScope) -> &Library {
        self.is_ready.wait();
        match scope {
            PageScope::Workspace(_) => &self.of_workspace,
            PageScope::Project(_) => &self.of_project,
        }
    }

    pub fn folder(&self, scope: &PageScope, folder: &str) -> Result<Listing<Page>> {
        self.library(scope).folder(scope, folder)
    }

    pub fn search(&self, scope: &PageScope, query: &str) -> Result<Listing<Page>> {
        self.library(scope).search(scope, query)
    }

    /// For the window, which hears of its changes from now on.
    pub fn follow(&self, scope: &PageScope, id: &str) -> Result<PageContent> {
        self.library(scope).follow(scope, id)
    }

    pub fn page(&self, scope: &PageScope, id: &str) -> Result<PageContent> {
        self.library(scope).page(scope, id)
    }

    pub fn project_name(&self, project: &ProjectId) -> Result<String> {
        Ok(self.store.project(project)?.name)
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
    of_schemas: Vec<BackendError>,
    of_templates: Vec<BackendError>,
    of_watch: Vec<BackendError>,
    of_defaults: Vec<BackendError>,
    untold: Vec<BackendError>,
    is_heard: bool,
}

impl Problems {
    /// Takes `now` in place of `known`. What was there already is no news.
    fn replace(
        known: &mut Vec<BackendError>,
        untold: &mut Vec<BackendError>,
        now: Vec<BackendError>,
    ) {
        untold.extend(now.iter().filter(|it| !known.contains(it)).cloned());
        *known = now;
    }
}

/// What the thread has.
struct Keeper {
    /// The thread must not keep them alive.
    pages: Weak<Pages>,
    folders: PageFolders,
    events: EventSender,
    /// For the watch of the files.
    news: Sender<News>,
    problems: Problems,
}

impl Keeper {
    fn run(mut self, heard: &Receiver<News>, is_ready: Ready) {
        // Before the first read, so that no change is missed. It ends with the thread.
        let _watcher = match self.watch() {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                let what = "Changes of the files of pages will be seen only after a restart";
                let error = BackendError::failed(what, error);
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
                &pages.store,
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
            let mut news = vec![first];
            let end = Instant::now() + GATHERING;
            while let Ok(next) = heard.recv_deadline(end) {
                news.push(next);
            }
            if news.iter().any(|it| matches!(it, News::End)) {
                return;
            }
            let Some(pages) = self.pages.upgrade() else {
                return;
            };
            self.take(&pages, news);
        }
    }

    fn watch(&self) -> notify::Result<RecommendedWatcher> {
        let news = self.news.clone();
        let mut watcher = notify::recommended_watcher(
            move |event: notify::Result<Event>| match event {
                Ok(event) if matches!(event.kind, EventKind::Access(_)) => {}
                Ok(event) => tell(&news, News::Files(event.paths)),
                Err(error) => {
                    tracing::warn!(%error, "a change of the files of pages may be missed");
                    tell(&news, News::Files(Vec::new()));
                }
            },
        )?;
        for folder in [&self.folders.pages, &self.folders.schemas] {
            watcher.watch(folder, RecursiveMode::Recursive)?;
        }
        Ok(watcher)
    }

    fn take(&mut self, pages: &Pages, news: Vec<News>) {
        let (mut files, mut changes) = (Vec::new(), Vec::new());
        let mut is_all = false;
        for news in news {
            match news {
                News::Files(paths) if paths.is_empty() => is_all = true,
                News::Files(paths) => files.extend(paths),
                News::Views(change) => changes.push(change),
                News::Heard => self.problems.is_heard = true,
                News::End => {}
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
            // The store tells of the views, which is the next news.
            self.read_schemas(pages);
        }
        if templates {
            self.read_templates(pages);
        }
        self.tell_of(pages, changes);
        if self.problems.is_heard && !self.problems.untold.is_empty() {
            let problems = std::mem::take(&mut self.problems.untold);
            self.events.send(&BackendEvent::PageProblems(problems));
        }
    }

    fn read_schemas(&mut self, pages: &Pages) {
        let now = match pages.store.load_schemas(&self.folders.schemas) {
            Ok(listing) => listing.problems,
            Err(error) => vec![error],
        };
        let problems = &mut self.problems;
        Problems::replace(&mut problems.of_schemas, &mut problems.untold, now);
    }

    fn read_templates(&mut self, pages: &Pages) {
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
            self.events
                .send(&BackendEvent::PagesChanged { workspace: None });
        }
        let problems = &mut self.problems;
        Problems::replace(&mut problems.of_templates, &mut problems.untold, now);
    }

    fn tell_of_pages(&self, changed: Vec<(PageScope, String)>) {
        for (scope, id) in changed {
            self.events.send(&BackendEvent::PageChanged { scope, id });
        }
    }

    /// The data have changed. Many changes of one workspace are one.
    fn tell_of(&self, pages: &Pages, changes: Vec<ViewsChanged>) {
        let mut gathered: Vec<(Option<WorkspaceId>, BTreeSet<String>)> = Vec::new();
        for change in changes {
            let known = gathered
                .iter_mut()
                .find(|(workspace, _)| *workspace == change.workspace);
            match known {
                Some((_, views)) => views.extend(change.views),
                None => gathered.push((change.workspace, change.views)),
            }
        }
        for (workspace, views) in gathered {
            // Whose a project is would be a read of the database. One of another workspace is only
            // asked for once more.
            let is_of = |scope: &PageScope| match (scope, &workspace) {
                (PageScope::Workspace(it), Some(workspace)) => it == workspace,
                _ => true,
            };
            let mut has_list = false;
            for library in [&pages.of_workspace, &pages.of_project] {
                let changed = library.views_changed(&views, is_of);
                has_list |= changed.has_list;
                self.tell_of_pages(changed.pages);
            }
            if has_list {
                self.events.send(&BackendEvent::PagesChanged { workspace });
            }
        }
    }
}
