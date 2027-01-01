//! The list that the window shows, and what the user does with it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use diagnostics::{Call, note};
use futures::StreamExt;
use futures::channel::oneshot;
use gpui_kit::{AppContext, Context, EventEmitter, Task};
use loadable::Loadable;

use crate::{Error, Store, Workspace, WorkspaceId, shifted};

/// What the list says. That it is another one is a `notify` too.
#[derive(Clone, Debug)]
pub enum Event {
    /// The list was read again.
    Listed,
    /// The user has added this one, or has opened a worktree that was there already.
    Added(Workspace),
    /// The first one is no longer in the list, nor the others, which are its worktrees. Their folders stay on
    /// the disk as they are.
    Removed(Vec<Workspace>),
    /// Something was not done.
    Failed {
        /// What, in words for the user.
        what: &'static str,
        /// Why.
        error: Error,
    },
}

/// The workspaces in the order of the user.
pub struct Workspaces {
    store: Arc<dyn Store>,
    list: Loadable<Vec<Workspace>, Error>,
    reading: Option<Task<()>>,
}

impl EventEmitter<Event> for Workspaces {}

impl Workspaces {
    /// Begins to read the list, and reads it again after each change.
    pub fn new(store: Arc<dyn Store>, cx: &mut Context<Self>) -> Self {
        // Before the first read, so that no change is missed.
        let mut changed = store.changed();
        cx.spawn(async move |this, cx| {
            while changed.next().await.is_some() {
                if this.update(cx, Self::read).is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            store,
            list: Loadable::Loading,
            reading: None,
        };
        this.read(cx);
        this
    }

    // What there is

    /// The list. A read that is under way leaves the last one here.
    #[must_use]
    pub fn list(&self) -> &Loadable<Vec<Workspace>, Error> {
        &self.list
    }

    /// Whether it can move by one place, up or down.
    #[must_use]
    pub fn can_shift(&self, id: &WorkspaceId, is_up: bool) -> bool {
        shifted(self.list.items(), id, is_up).is_some()
    }

    // Reading

    /// Reads the list again.
    fn read(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let reading = cx.background_spawn(async move {
            Call::new("workspace", "workspaces", "").observe(|| store.list())
        });
        // A new reading takes the place of the old one.
        self.reading = Some(cx.spawn(async move |this, cx| {
            let list = reading.await;
            let told = this.update(cx, |this, cx| {
                if let Err(error) = &list {
                    let (what, error) = ("Cannot load: workspaces", error.clone());
                    cx.emit(Event::Failed { what, error });
                }
                this.list = list.into();
                cx.emit(Event::Listed);
                cx.notify();
            });
            if told.is_err() {
                tracing::trace!("the list was read after the window was closed");
            }
        }));
    }

    /// Reads it again after a failure. A list that is here stays meanwhile.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        note("retry", "workspaces");
        if self.list.error().is_some() {
            self.list = Loadable::Loading;
        }
        self.read(cx);
        cx.notify();
    }

    /// Looks whether their folders are on the disk.
    pub fn look(&mut self, cx: &mut Context<Self>) {
        self.read(cx);
    }

    // Changes, each of which the store tells of, so the list is read again

    /// Adds the folder. `main` is that of the repository it is a worktree of.
    pub fn add(
        &mut self,
        folder: PathBuf,
        main: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        note("add workspace", folder.display());
        self.change(
            "The workspace was not added",
            "add_workspace",
            format!("{}, main {main:?}", folder.display()),
            move |store| {
                let added = add(store, &folder, main.as_deref())?;
                Ok(Some(Event::Added(added)))
            },
            cx,
        )
        .detach();
    }

    /// Adds a worktree of the repository over `main`, or finds the one that is there. So two clicks open it
    /// once.
    pub fn open_worktree(
        &mut self,
        folder: PathBuf,
        main: PathBuf,
        cx: &mut Context<Self>,
    ) {
        note("open worktree", folder.display());
        self.change(
            "The worktree was not opened",
            "open_worktree",
            format!("{}, main {}", folder.display(), main.display()),
            move |store| match add(store, &folder, Some(&main)) {
                Err(Error::Known(cwd)) => {
                    let mut all = store.list()?.into_iter();
                    let known = all.find(|it| it.cwd == cwd);
                    // Another window could have removed it just now.
                    let known = known.ok_or(Error::Missing(cwd))?;
                    Ok(Some(Event::Added(known)))
                }
                added => Ok(Some(Event::Added(added?))),
            },
            cx,
        )
        .detach();
    }

    /// Gives it another name. The answer is also told as [`Event::Failed`].
    pub fn rename(
        &mut self,
        id: WorkspaceId,
        name: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), Error>> {
        note("rename workspace", format!("{id} to {name}"));
        self.change(
            "The workspace was not renamed",
            "rename_workspace",
            format!("{id} to {name}"),
            move |store| store.rename(&id, &name).map(|()| None),
            cx,
        )
    }

    /// Takes it out of the list with its worktrees. The user has agreed to what is lost with them.
    pub fn remove(&mut self, id: WorkspaceId, cx: &mut Context<Self>) {
        self.change(
            "The workspace was not removed",
            "remove_workspace",
            id.to_string(),
            move |store| store.remove(&id).map(Event::Removed).map(Some),
            cx,
        )
        .detach();
    }

    /// Moves it by one place, up or down, see [`shifted`].
    pub fn shift(&mut self, id: WorkspaceId, is_up: bool, cx: &mut Context<Self>) {
        let params = format!("{id}, up: {is_up}");
        note("move workspace", &params);
        self.change(
            "The workspace was not moved",
            "move_workspace",
            params,
            move |store| store.shift(&id, is_up).map(|()| None),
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
            Call::new("workspace", operation, &params)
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

fn add(
    store: &dyn Store,
    folder: &Path,
    main: Option<&Path>,
) -> Result<Workspace, Error> {
    match main {
        Some(main) => store.add_worktree(folder, main),
        None => store.add(folder),
    }
}
