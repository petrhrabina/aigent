//! The changes of the folder that the tools work over, and what is done with them.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use diagnostics::{Call, note};
use futures::StreamExt;
use futures::channel::oneshot;
use gpui_kit::{AppContext, Context, Entity, EventEmitter, Task};
use loadable::Loadable;
use serde_json::{Value, json};

use crate::{Change, Changed, Diff, Error, HOOKS, Repositories, Status};

/// What the changes say. That they are others is a `notify` too.
#[derive(Clone, Debug)]
pub enum Event {
    /// The state was read again.
    Read,
    /// The diffs of the folder can be others.
    Patches(PathBuf),
    /// There is a new commit.
    Committed,
    /// The files are as in the last commit.
    ThrownAway,
    /// Something was not done.
    Failed {
        /// What, in words for the user.
        what: &'static str,
        /// Why.
        error: Error,
    },
}

/// The state of git in one folder.
pub struct Changes {
    repositories: Arc<dyn Repositories>,
    cwd: Option<PathBuf>,
    status: Loadable<Status, Error>,
    reading: Option<Task<()>>,
    is_committing: bool,
    commit_error: Option<Error>,
}

impl EventEmitter<Event> for Changes {}

impl Changes {
    /// Over no folder yet, see [`Self::show`].
    pub fn new(repositories: Arc<dyn Repositories>, cx: &mut Context<Self>) -> Self {
        let mut changed = repositories.changed();
        cx.spawn(async move |this, cx| {
            while let Some(changed) = changed.next().await {
                let told = this.update(cx, |this, cx| this.on_changed(changed, cx));
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            repositories,
            cwd: None,
            status: Loadable::Loading,
            reading: None,
            is_committing: false,
            commit_error: None,
        }
    }

    fn on_changed(&mut self, changed: Changed, cx: &mut Context<Self>) {
        match changed {
            Changed::Status(cwd) if self.cwd.as_ref() == Some(&cwd) => self.read(cx),
            // When it is shown, it is read anew.
            Changed::Status(_) => {}
            Changed::Patches(cwd) => cx.emit(Event::Patches(cwd)),
        }
    }

    // What there is

    /// The folder, `None` when there is none to look at.
    #[must_use]
    pub fn cwd(&self) -> Option<&Path> {
        self.cwd.as_deref()
    }

    /// The branch and the changed files.
    #[must_use]
    pub fn status(&self) -> &Loadable<Status, Error> {
        &self.status
    }

    /// The changed files, none while they are not known.
    #[must_use]
    pub fn changed(&self) -> &[Change] {
        self.status.ready().map_or(&[], |it| &it.changes)
    }

    /// Whether a commit is under way. Until its end nothing can be staged or thrown away.
    #[must_use]
    pub fn is_committing(&self) -> bool {
        self.is_committing
    }

    /// Why the last commit in the folder was not made, until the user has read it.
    #[must_use]
    pub fn commit_error(&self) -> Option<&Error> {
        self.commit_error.as_ref()
    }

    /// A diff of the file in any folder, or of all changed ones when `path` is `None`.
    pub fn diff(
        &self,
        cwd: &Path,
        path: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Entity<Diff> {
        let diff = Diff::of(self.repositories.clone(), cwd, path);
        cx.new(|_| diff)
    }

    /// For the journal of problems.
    #[must_use]
    pub fn snapshot(&self) -> Value {
        json!({ "status": self.status.status(), "committing": self.is_committing })
    }

    // The folder

    /// The tools work over another folder now.
    pub fn show(&mut self, cwd: Option<PathBuf>, cx: &mut Context<Self>) {
        self.cwd = cwd;
        self.status = Loadable::Loading;
        self.commit_error = None;
        self.reading = None;
        self.read(cx);
        cx.notify();
    }

    /// Reads the state again, the old one stays until the new one is here.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd.clone() else {
            return;
        };
        let repositories = self.repositories.clone();
        let reading = cx.background_spawn(async move {
            Call::new("git", "git_status", &cwd.display().to_string())
                .observe(|| repositories.status(&cwd))
        });
        // A new reading takes the place of the old one.
        self.reading = Some(cx.spawn(async move |this, cx| {
            let status = reading.await;
            let told = this.update(cx, |this, cx| {
                if let Err(error) = &status {
                    let what = "Cannot load: git_status";
                    let error = error.clone();
                    cx.emit(Event::Failed { what, error });
                }
                this.status = status.into();
                cx.emit(Event::Read);
                cx.notify();
            });
            if told.is_err() {
                tracing::trace!("git has answered after the window was closed");
            }
        }));
    }

    /// Reads it again after a failure.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        note("retry", "git");
        self.status = Loadable::Loading;
        self.read(cx);
        cx.notify();
    }

    // Staging and the commit

    /// Puts the changes into the next commit as they are on the disk now, or takes them out of it.
    pub fn set_staged(
        &mut self,
        changes: &[Change],
        is_staged: bool,
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<_> = changes.iter().flat_map(Change::paths).collect();
        note("stage", format!("{}, {is_staged}", named(&paths)));
        // git takes the index as it is when the hooks have ended, so this would get into the commit.
        if self.is_committing || paths.is_empty() {
            return;
        }
        let Some(cwd) = self.cwd.clone() else {
            return;
        };
        let params = format!("{} {}, {is_staged}", cwd.display(), named(&paths));
        self.ask(
            "The change was not staged",
            "set_staged",
            params,
            move |git| git.set_staged(&cwd, &paths, is_staged),
            // The repository says that it has changed.
            |_, _| {},
            cx,
        );
    }

    /// Commits what is staged. It takes as long as the hooks of the repository do, the rest of the
    /// window works meanwhile. The answer is whether there is a new commit.
    pub fn commit(&mut self, message: String, cx: &mut Context<Self>) -> Task<bool> {
        note("commit", &message);
        let Some(cwd) = self.cwd.clone().filter(|_| !self.is_committing) else {
            return Task::ready(false);
        };
        self.is_committing = true;
        self.commit_error = None;
        cx.notify();
        let (repositories, folder) = (self.repositories.clone(), cwd.clone());
        let ended = cx.background_spawn(async move {
            let params = cwd.display().to_string();
            let call = Call {
                limit: HOOKS,
                ..Call::new("git", "commit", &params)
            };
            call.observe(|| repositories.commit(&cwd, &message))
        });
        let (sender, receiver) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            let ended = ended.await;
            let is_done = ended.is_ok();
            let told =
                this.update(cx, |this, cx| this.committed(&folder, ended, cx));
            if told.is_err() || sender.send(is_done).is_err() {
                tracing::trace!("nobody waits for the end of the commit");
            }
        })
        .detach();
        cx.background_spawn(async move { receiver.await.unwrap_or(false) })
    }

    fn committed(
        &mut self,
        cwd: &Path,
        ended: Result<(), Error>,
        cx: &mut Context<Self>,
    ) {
        self.is_committing = false;
        match ended {
            Ok(()) => cx.emit(Event::Committed),
            Err(error) => {
                // The tools can work over another folder by now.
                if self.cwd() == Some(cwd) {
                    self.commit_error = Some(error.clone());
                }
                let what = "The commit was not made";
                cx.emit(Event::Failed { what, error });
            }
        }
        cx.notify();
    }

    /// The user has read why the commit was not made.
    pub fn dismiss_commit_error(&mut self, cx: &mut Context<Self>) {
        note("dismiss the error of a commit", "");
        self.commit_error = None;
        cx.notify();
    }

    /// Brings the files back to the last commit. The user was asked before.
    pub fn throw_away(
        &mut self,
        cwd: PathBuf,
        changes: &[Change],
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<_> = changes.iter().flat_map(Change::paths).collect();
        self.ask(
            "The changes were not thrown away",
            "throw_away",
            format!("{} {}", cwd.display(), named(&paths)),
            move |git| git.throw_away(&cwd, &paths),
            |_, cx| cx.emit(Event::ThrownAway),
            cx,
        );
    }

    /// Has git do something in the background. `what` was not done when it fails.
    fn ask(
        &mut self,
        what: &'static str,
        operation: &'static str,
        params: String,
        call: impl FnOnce(&dyn Repositories) -> Result<(), Error> + Send + 'static,
        done: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let repositories = self.repositories.clone();
        let asked = cx.background_spawn(async move {
            Call::new("git", operation, &params)
                .observe(|| call(repositories.as_ref()))
        });
        cx.spawn(async move |this, cx| {
            let ended = asked.await;
            let told = this.update(cx, |this, cx| {
                match ended {
                    Ok(()) => done(this, cx),
                    Err(error) => cx.emit(Event::Failed { what, error }),
                }
                cx.notify();
            });
            if told.is_err() {
                tracing::trace!("git has ended after the window was closed");
            }
        })
        .detach();
    }
}

/// The paths for the log, which thousands of them would flood.
fn named(paths: &[String]) -> String {
    match paths {
        [] => "nothing".to_string(),
        [path] => path.clone(),
        [first, ..] => format!("{first} and {} more", paths.len() - 1),
    }
}
