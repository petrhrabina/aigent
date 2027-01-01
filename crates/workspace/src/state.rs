//! The list that the window shows, and what the user does with it.

use std::path::PathBuf;
use std::sync::Arc;

use diagnostics::{Call, note};
use futures::StreamExt;
use futures::channel::oneshot;
use gpui_kit::{AppContext, Context, EventEmitter, Task};
use loadable::Loadable;

use crate::{Error, Store, Workspace, WorkspaceId};

/// What the list says. That it is another one is a `notify` too.
#[derive(Clone, Debug)]
pub enum Event {
    /// The list was read again.
    Listed,
    /// The user has added this one.
    Added(Workspace),
    /// This one is no longer in the list. Its folder stays on the disk as it is.
    Removed(Workspace),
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

    /// Where it would be after a move by one place, up or down. `None` at the end of the list.
    #[must_use]
    pub fn neighbour(&self, id: &WorkspaceId, is_up: bool) -> Option<usize> {
        let list = self.list.items();
        let index = list.iter().position(|it| it.id == *id)?;
        if is_up {
            index.checked_sub(1)
        } else {
            Some(index + 1).filter(|next| *next < list.len())
        }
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

    // Changes, each of which the store tells of, so the list is read again

    /// Adds the folder.
    pub fn add(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        note("add workspace", folder.display());
        self.change(
            "The workspace was not added",
            "add_workspace",
            folder.display().to_string(),
            move |store| store.add(&folder).map(Event::Added).map(Some),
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

    /// Takes it out of the list. The user has agreed to what is lost with it.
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

    /// Moves it by one place, up or down. At the end of the list it stays.
    pub fn shift(&mut self, id: WorkspaceId, is_up: bool, cx: &mut Context<Self>) {
        note("move workspace", format!("{id}, up: {is_up}"));
        let Some(to) = self.neighbour(&id, is_up) else {
            return;
        };
        self.change(
            "The workspace was not moved",
            "move_workspace",
            format!("{id} to {to}"),
            move |store| store.move_to(&id, to).map(|()| None),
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
