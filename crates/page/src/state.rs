//! The pages of the workspace in sight: the open one, and those that an agent gets.

use std::sync::Arc;

use diagnostics::{Call, note};
use futures::StreamExt;
use gpui_kit::{AppContext, Context, EventEmitter, Task};
use loadable::{Listing, Loadable};
use project::ProjectId;
use workspace::WorkspaceId;

use crate::{Content, ContextPage, Error, News, Scope, Source};

/// What the pages say. That something of them is another is a `notify`.
#[derive(Clone, Debug)]
pub enum Event {
    /// The templates, the schemas or the records are others, also in a workspace out of sight.
    Changed,
    /// Something is wrong with the files as a whole. Each problem comes once.
    Problem(Error),
    /// A folder of what an agent gets could not be read. It can come with each reading.
    Incomplete(Error),
    /// Something was not done.
    Failed {
        /// What, in words for the user.
        what: &'static str,
        /// Why.
        error: Error,
    },
}

/// The page that is read.
struct Open {
    scope: Scope,
    id: String,
    content: Loadable<Arc<Content>, Error>,
    reading: Option<Task<()>>,
    /// It has changed since the reading began.
    is_stale: bool,
}

/// The pages of one workspace and of one of its projects.
pub struct Pages {
    source: Arc<dyn Source>,
    workspace: Option<WorkspaceId>,
    project: Option<ProjectId>,
    version: usize,
    open: Option<Open>,
    context: Loadable<Vec<ContextPage>, Error>,
    gathering: Option<Task<()>>,
}

impl EventEmitter<Event> for Pages {}

impl Pages {
    /// Of no workspace yet, see [`Self::show`].
    pub fn new(source: Arc<dyn Source>, cx: &mut Context<Self>) -> Self {
        let mut news = source.changed();
        cx.spawn(async move |this, cx| {
            while let Some(news) = news.next().await {
                if this.update(cx, |this, cx| this.hear(news, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            source,
            workspace: None,
            project: None,
            version: 0,
            open: None,
            context: Loadable::Loading,
            gathering: None,
        }
    }

    // What there is

    /// Who reads them, for the trees of pages, which load themselves.
    #[must_use]
    pub fn source(&self) -> Arc<dyn Source> {
        self.source.clone()
    }

    /// Grows whenever the list of pages in sight can be another, so that who has read it knows that it
    /// is old.
    #[must_use]
    pub fn version(&self) -> usize {
        self.version
    }

    /// The open page, `None` when none is. It stays in sight while it is read again.
    #[must_use]
    pub fn content(&self) -> Option<&Loadable<Arc<Content>, Error>> {
        self.open.as_ref().map(|it| &it.content)
    }

    /// What an agent that works on the project gets.
    #[must_use]
    pub fn context(&self) -> &Loadable<Vec<ContextPage>, Error> {
        &self.context
    }

    // What is in sight

    /// The window shows this workspace and this project of it.
    pub fn show(
        &mut self,
        workspace: Option<WorkspaceId>,
        project: Option<ProjectId>,
        cx: &mut Context<Self>,
    ) {
        if self.workspace == workspace && self.project == project {
            return;
        }
        self.workspace = workspace;
        self.project = project;
        self.context = Loadable::Loading;
        self.gathering = None;
        self.gather(cx);
        cx.notify();
    }

    /// Opens this page, `None` closes the open one.
    pub fn open(&mut self, page: Option<(Scope, String)>, cx: &mut Context<Self>) {
        let open = self.open.as_ref().map(|it| (&it.scope, &it.id));
        if open == page.as_ref().map(|(scope, id)| (scope, id)) {
            return;
        }
        self.open = page.map(|(scope, id)| Open {
            scope,
            id,
            content: Loadable::Loading,
            reading: None,
            is_stale: false,
        });
        self.read(cx);
        cx.notify();
    }

    /// Reads the open page again after a failure.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        note("retry", "page");
        if let Some(open) = &mut self.open {
            open.content = Loadable::Loading;
        }
        self.read(cx);
        cx.notify();
    }

    /// Reads again what an agent gets, after a failure.
    pub fn retry_context(&mut self, cx: &mut Context<Self>) {
        note("retry", "context of agents");
        self.context = Loadable::Loading;
        self.gather(cx);
        cx.notify();
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::List { workspace } => {
                let shown = self.workspace.as_ref();
                let is_shown = workspace.is_none_or(|it| Some(&it) == shown);
                if is_shown && shown.is_some() {
                    self.version += 1;
                    self.gather(cx);
                    cx.notify();
                }
                cx.emit(Event::Changed);
            }
            News::Page { scope, id } => {
                let Some(open) = &mut self.open else { return };
                if open.scope != scope || open.id != id {
                    return;
                }
                // A reading is not cut off, or a page that changes all the time would never come.
                if open.reading.is_some() {
                    open.is_stale = true;
                } else {
                    self.read(cx);
                }
            }
            News::Problems(problems) => {
                for problem in problems {
                    cx.emit(Event::Problem(problem));
                }
            }
        }
    }

    // Reading

    fn read(&mut self, cx: &mut Context<Self>) {
        let source = self.source.clone();
        let Some(open) = &mut self.open else { return };
        let (scope, id) = (open.scope.clone(), open.id.clone());
        let reading = cx.background_spawn(async move {
            Call::new("page", "page", &format!("{scope:?} {id}"))
                .observe(|| source.follow(&scope, &id))
        });
        open.is_stale = false;
        // A page that is opened meanwhile takes the place of this one with its reading.
        open.reading = Some(cx.spawn(async move |this, cx| {
            let content = reading.await;
            let told = this.update(cx, |this, cx| {
                let Some(open) = &mut this.open else { return };
                open.reading = None;
                if let Err(error) = &content {
                    let (what, error) = ("Cannot load: page", error.clone());
                    cx.emit(Event::Failed { what, error });
                }
                open.content = content.map(Arc::new).into();
                if open.is_stale {
                    this.read(cx);
                }
                cx.notify();
            });
            if told.is_err() {
                tracing::trace!("a page was read after the window was closed");
            }
        }));
    }

    /// Reads what an agent gets. The old list stays in sight meanwhile.
    fn gather(&mut self, cx: &mut Context<Self>) {
        let (Some(workspace), Some(project)) =
            (self.workspace.clone(), self.project.clone())
        else {
            return;
        };
        if self.context.error().is_some() {
            self.context = Loadable::Loading;
        }
        let source = self.source.clone();
        let gathering = cx.background_spawn(async move {
            Call::new("page", "context", project.as_str())
                .observe(|| source.context(&workspace, &project))
        });
        // A new reading takes the place of the old one.
        self.gathering = Some(cx.spawn(async move |this, cx| {
            let context = gathering.await;
            let told = this.update(cx, |this, cx| {
                this.context = match context {
                    Ok(Listing { items, problems }) => {
                        for problem in problems {
                            cx.emit(Event::Incomplete(problem));
                        }
                        Loadable::Ready(items)
                    }
                    Err(error) => {
                        let what = "Cannot load: context of agents";
                        let told = error.clone();
                        cx.emit(Event::Failed { what, error: told });
                        Loadable::Failed(error)
                    }
                };
                cx.notify();
            });
            if told.is_err() {
                tracing::trace!("pages were read after the window was closed");
            }
        }));
    }
}
