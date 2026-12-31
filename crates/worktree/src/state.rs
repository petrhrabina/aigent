//! The worktrees of the workspace in sight, and what the user does with them.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use diagnostics::{Call, SLOW, note};
use futures::StreamExt;
use futures::channel::oneshot;
use gpui_kit::{AppContext, Context, EventEmitter, Task};
use loadable::Loadable;
use project::ProjectId;

use crate::{Error, Loss, New, Store, Worktree, WorktreeId};

/// What the worktrees say. That they are others is a `notify` too.
#[derive(Clone, Debug)]
pub enum Event {
    /// The list was read again.
    Listed,
    /// A worktree has come, gone or moved to another project, so the threads can belong elsewhere.
    Changed,
    /// The user has removed one.
    Removed {
        /// Whether something was in its changed files. That is in the trash.
        had_files: bool,
    },
    /// Something was not done.
    Failed {
        /// What, in words for the user.
        what: &'static str,
        /// Why.
        error: Error,
    },
}

/// The worktrees of one workspace.
pub struct Worktrees {
    store: Arc<dyn Store>,
    main: Option<PathBuf>,
    list: Loadable<Vec<Worktree>, Error>,
    /// Those whose removal is under way. A large folder takes a while.
    removed: Vec<WorktreeId>,
    reading: Option<Task<()>>,
}

impl EventEmitter<Event> for Worktrees {}

impl Worktrees {
    /// Of no workspace yet, see [`Self::show`].
    pub fn new(store: Arc<dyn Store>, cx: &mut Context<Self>) -> Self {
        let mut changed = store.changed();
        cx.spawn(async move |this, cx| {
            while let Some(cwd) = changed.next().await {
                let told = this.update(cx, |this, cx| {
                    // Of another workspace, which is read when it is shown.
                    if !this.has_folder(&cwd) {
                        return;
                    }
                    this.read(cx);
                    cx.emit(Event::Changed);
                });
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            store,
            main: None,
            list: Loadable::Loading,
            removed: Vec::new(),
            reading: None,
        }
    }

    fn has_folder(&self, cwd: &PathBuf) -> bool {
        self.main.as_ref() == Some(cwd)
            || self.list.items().iter().any(|it| it.cwd == *cwd)
    }

    // What there is

    /// Those of all projects, and those in none.
    #[must_use]
    pub fn list(&self) -> &Loadable<Vec<Worktree>, Error> {
        &self.list
    }

    /// The one with this id, when it is here.
    #[must_use]
    pub fn find(&self, id: &WorktreeId) -> Option<&Worktree> {
        self.list.items().iter().find(|it| it.id == *id)
    }

    /// Whether its removal is under way.
    #[must_use]
    pub fn is_removed(&self, id: &WorktreeId) -> bool {
        self.removed.contains(id)
    }

    // Reading

    /// The window shows another workspace now, `None` is none.
    pub fn show(&mut self, main: Option<PathBuf>, cx: &mut Context<Self>) {
        self.store.watch(main.as_deref());
        self.main = main;
        self.list = Loadable::Loading;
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
            Call::new("worktree", "worktrees", &main.display().to_string())
                .observe(|| store.list(&main))
        });
        // A new reading takes the place of the old one.
        self.reading = Some(cx.spawn(async move |this, cx| {
            let list = reading.await;
            let told = this.update(cx, |this, cx| {
                if let Err(error) = &list {
                    let (what, error) = ("Cannot load: worktrees", error.clone());
                    cx.emit(Event::Failed { what, error });
                }
                this.list = list.into();
                cx.emit(Event::Listed);
                cx.notify();
            });
            if told.is_err() {
                tracing::trace!("worktrees were read after the window was closed");
            }
        }));
    }

    /// Reads them again after a failure.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        note("retry", "worktrees");
        self.list = Loadable::Loading;
        self.read(cx);
        cx.notify();
    }

    // Changes

    /// Makes a worktree. It takes as long as the hooks of the repository do, the rest of the window works
    /// meanwhile. A failure is also told as [`Event::Failed`].
    pub fn add(
        &mut self,
        new: New,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), Error>> {
        note("add worktree", format!("{new:?}"));
        self.change(
            git::HOOKS,
            "The worktree was not added",
            "add_worktree",
            format!("{new:?}"),
            move |store| store.add(&new).map(drop),
            |this, _, cx| this.read(cx),
            cx,
        )
    }

    /// Puts it in a project, `None` takes it out of its own. Its threads go with it.
    pub fn assign(
        &mut self,
        id: WorktreeId,
        project: Option<ProjectId>,
        cx: &mut Context<Self>,
    ) {
        note("move worktree", format!("{id} to {project:?}"));
        let Some(main) = self.main.clone() else {
            return;
        };
        self.change(
            SLOW,
            "The worktree was not moved",
            "assign_worktree",
            format!("{id} to {project:?}"),
            // The store says that it has changed.
            move |store| store.assign(&main, &id, project.as_ref()),
            |_, _, _| {},
            cx,
        )
        .detach();
    }

    /// What would be lost with it now.
    pub fn loss(
        &self,
        id: WorktreeId,
        cx: &Context<Self>,
    ) -> Task<Result<Loss, Error>> {
        let (store, main) = (self.store.clone(), self.main.clone());
        cx.background_spawn(async move {
            let main = main.ok_or_else(|| Error::Unknown(id.clone()))?;
            Call::new("worktree", "worktree_loss", id.as_str())
                .observe(|| store.loss(&main, &id))
        })
    }

    /// Removes it. The user has agreed to `loss`, and to that of the branch when `with_branch`.
    pub fn remove(
        &mut self,
        id: &WorktreeId,
        loss: Loss,
        with_branch: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(main) = self.main.clone() else {
            return;
        };
        self.removed.push(id.clone());
        cx.notify();
        let had_files = !loss.files.is_empty();
        let (of_store, removed) = (id.clone(), id.clone());
        self.change(
            git::HOOKS,
            "The worktree was not removed",
            "remove_worktree",
            format!("{id}, with its branch: {with_branch}"),
            move |store| store.remove(&main, &of_store, &loss, with_branch),
            move |this, is_done, cx| {
                this.removed.retain(|it| *it != removed);
                if is_done {
                    cx.emit(Event::Removed { had_files });
                }
                // After a failure too: git can have done a part of it.
                this.read(cx);
                cx.emit(Event::Changed);
            },
            cx,
        )
        .detach();
    }

    /// Makes a change that nothing cancels, `done` hears whether it was made.
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    fn change(
        &mut self,
        limit: Duration,
        what: &'static str,
        operation: &'static str,
        params: String,
        change: impl FnOnce(&dyn Store) -> Result<(), Error> + Send + 'static,
        done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), Error>> {
        let store = self.store.clone();
        let changing = cx.background_spawn(async move {
            let call = Call {
                limit,
                ..Call::new("worktree", operation, &params)
            };
            call.observe(|| change(store.as_ref()))
        });
        let (sender, receiver) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            let changed = changing.await;
            let told = this.update(cx, |this, cx| {
                if let Err(error) = &changed {
                    let error = error.clone();
                    cx.emit(Event::Failed { what, error });
                }
                done(this, changed.is_ok(), cx);
                cx.notify();
            });
            // Who does not wait for the result has dropped the receiver. That is no error.
            if told.is_err() || sender.send(changed).is_err() {
                tracing::trace!("nobody waits for the result of {operation}");
            }
        })
        .detach();
        cx.background_spawn(async move {
            receiver.await.unwrap_or(Err(Error::Interrupted))
        })
    }
}
