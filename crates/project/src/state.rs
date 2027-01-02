//! The projects of the workspace in sight, and what the user does with them.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use diagnostics::{Call, note};
use futures::StreamExt;
use futures::channel::oneshot;
use gpui_kit::{AppContext, Context, EventEmitter, Task};
use loadable::Loadable;

use crate::{Error, Project, ProjectId, Store};

/// What the projects say. That they are others is a `notify`.
#[derive(Clone, Debug)]
pub enum Event {
    /// The user has made this one.
    Added(Project),
    /// Something was not done.
    Failed {
        /// What, in words for the user.
        what: &'static str,
        /// Why.
        error: Error,
    },
}

/// The projects of one workspace.
pub struct Projects {
    store: Arc<dyn Store>,
    main: Option<PathBuf>,
    list: Loadable<Vec<Project>, Error>,
    reading: Option<Task<()>>,
}

impl EventEmitter<Event> for Projects {}

impl Projects {
    /// Of no workspace yet, see [`Self::show`].
    pub fn new(store: Arc<dyn Store>, cx: &mut Context<Self>) -> Self {
        let mut changed = store.changed();
        cx.spawn(async move |this, cx| {
            while changed.next().await.is_some() {
                if this.update(cx, Self::read).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            store,
            main: None,
            list: Loadable::Loading,
            reading: None,
        }
    }

    // What there is

    /// The main folder of the workspace.
    #[must_use]
    pub fn main(&self) -> Option<&Path> {
        self.main.as_deref()
    }

    /// The archived ones too, the oldest first.
    #[must_use]
    pub fn list(&self) -> &Loadable<Vec<Project>, Error> {
        &self.list
    }

    /// The one with this id, when it is here.
    #[must_use]
    pub fn find(&self, id: &ProjectId) -> Option<&Project> {
        self.list.items().iter().find(|it| it.id == *id)
    }

    // Reading

    /// The window shows another workspace now, `None` is none. A worktree has the same projects as its
    /// repository, so the list stays until it is read again.
    pub fn show(&mut self, main: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.main != main {
            self.list = Loadable::Loading;
        }
        self.main = main;
        self.reading = None;
        self.read(cx);
        cx.notify();
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(main) = self.main.clone() else {
            return;
        };
        let store = self.store.clone();
        let reading = cx.background_spawn(async move {
            Call::new("project", "projects", &main.display().to_string())
                .observe(|| store.list(&main))
        });
        // A new reading takes the place of the old one.
        self.reading = Some(cx.spawn(async move |this, cx| {
            let list = reading.await;
            let told = this.update(cx, |this, cx| {
                if let Err(error) = &list {
                    let (what, error) = ("Cannot load: projects", error.clone());
                    cx.emit(Event::Failed { what, error });
                }
                this.list = list.into();
                cx.notify();
            });
            if told.is_err() {
                tracing::trace!("projects were read after the window was closed");
            }
        }));
    }

    /// Reads them again after a failure.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        note("retry", "projects");
        self.list = Loadable::Loading;
        self.read(cx);
        cx.notify();
    }

    // Changes, each of which the store tells of, so the list is read again

    /// Makes a project in the workspace. The answer is also told as an [`Event`].
    pub fn add(
        &mut self,
        name: String,
        description: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), Error>> {
        note("create project", &name);
        let Some(main) = self.main.clone() else {
            return Task::ready(Ok(()));
        };
        self.change(
            "The project was not created",
            "create_project",
            format!("{name} in {}", main.display()),
            move |store| {
                let added = store.add(&main, &name, &description)?;
                Ok(Some(Event::Added(added)))
            },
            cx,
        )
    }

    /// Gives it another name. A failure is also told as [`Event::Failed`].
    pub fn rename(
        &mut self,
        id: ProjectId,
        name: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), Error>> {
        note("rename project", format!("{id} to {name}"));
        self.change(
            "The project was not renamed",
            "rename_project",
            format!("{id} to {name}"),
            move |store| store.rename(&id, &name).map(|()| None),
            cx,
        )
    }

    /// Gives it another description. A failure is also told as [`Event::Failed`].
    pub fn describe(
        &mut self,
        id: ProjectId,
        description: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), Error>> {
        note("describe project", &id);
        self.change(
            "The description was not changed",
            "describe_project",
            id.to_string(),
            move |store| store.describe(&id, &description).map(|()| None),
            cx,
        )
    }

    /// Puts it away, or takes it back.
    pub fn set_archived(
        &mut self,
        id: ProjectId,
        is_archived: bool,
        cx: &mut Context<Self>,
    ) {
        note("archive project", format!("{id}, {is_archived}"));
        self.change(
            "The project was not changed",
            "set_project_archived",
            format!("{id}, {is_archived}"),
            move |store| store.set_archived(&id, is_archived).map(|()| None),
            cx,
        )
        .detach();
    }

    /// Makes a change that nothing cancels, and tells of the event it has brought or of the failure.
    fn change(
        &mut self,
        what: &'static str,
        operation: &'static str,
        params: String,
        change: impl FnOnce(&dyn Store) -> Result<Option<Event>, Error> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), Error>> {
        let store = self.store.clone();
        let changing = cx.background_spawn(async move {
            Call::new("project", operation, &params)
                .observe(|| change(store.as_ref()))
        });
        let (sender, receiver) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            let changed = changing.await;
            let told = this.update(cx, |_, cx| match changed {
                Ok(event) => {
                    if let Some(event) = event {
                        cx.emit(event);
                    }
                    Ok(())
                }
                Err(error) => {
                    let told = error.clone();
                    cx.emit(Event::Failed { what, error: told });
                    Err(error)
                }
            });
            // Who does not wait for the result has dropped the receiver. That is no error.
            if !told.is_ok_and(|ended| sender.send(ended).is_ok()) {
                tracing::trace!("nobody waits for the result of {operation}");
            }
        })
        .detach();
        cx.background_spawn(async move {
            // The window is gone, so nobody is told.
            receiver.await.unwrap_or(Ok(()))
        })
    }
}
