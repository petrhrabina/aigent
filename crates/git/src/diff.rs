//! One diff that somebody looks at.

use std::path::Path;
use std::sync::Arc;

use diagnostics::Call;
use gpui_kit::{AppContext, Context, EventEmitter, Task};
use loadable::Loadable;

use crate::{Error, Patch, Repositories};

/// Where the patch comes from.
type Read = Arc<dyn Fn() -> Result<Patch, Error> + Send + Sync>;

/// A diff. It is read when it is looked at, and the old patch stays until the new one is here. When they
/// are the same, nothing is told and nothing has to be drawn. That it is another is a `notify`, and each
/// failure is an event.
pub struct Diff {
    read: Read,
    /// What it is of, for the log.
    of: Arc<str>,
    patch: Loadable<Arc<Patch>, Error>,
    reading: Option<Task<()>>,
    /// Something has changed since the reading began.
    again: bool,
}

impl EventEmitter<Error> for Diff {}

impl Diff {
    /// What the file has against the last commit, or all changed ones when `path` is `None`.
    #[must_use]
    pub fn of(
        repositories: Arc<dyn Repositories>,
        cwd: &Path,
        path: Option<&str>,
    ) -> Self {
        let of = format!("{} {}", cwd.display(), path.unwrap_or("all changes"));
        let (cwd, path) = (cwd.to_path_buf(), path.map(str::to_string));
        Self::from(&of, move || repositories.diff(&cwd, path.as_deref()))
    }

    /// One that git knows nothing of, such as of an edit in a conversation. `of` is for the log.
    pub fn from(
        of: &str,
        read: impl Fn() -> Result<Patch, Error> + Send + Sync + 'static,
    ) -> Self {
        Self {
            read: Arc::new(read),
            of: of.into(),
            patch: Loadable::Loading,
            reading: None,
            again: false,
        }
    }

    /// The patch as it was read last.
    #[must_use]
    pub fn patch(&self) -> &Loadable<Arc<Patch>, Error> {
        &self.patch
    }

    /// Reads it again. One reading goes at a time, so that with files that change all the time there
    /// still is an end of one.
    pub fn look(&mut self, cx: &mut Context<Self>) {
        if self.reading.is_some() {
            self.again = true;
            return;
        }
        if self.patch.error().is_some() {
            self.patch = Loadable::Loading;
            cx.notify();
        }
        let (read, of) = (self.read.clone(), self.of.clone());
        let reading = cx.background_spawn(async move {
            let call = Call {
                is_quiet: true,
                ..Call::new("git", "diff", &of)
            };
            call.observe(|| read())
        });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            let told = this.update(cx, |this, cx| this.read(read, cx));
            if told.is_err() {
                tracing::trace!("a diff was read after it was closed");
            }
        }));
    }

    fn read(&mut self, read: Result<Patch, Error>, cx: &mut Context<Self>) {
        self.reading = None;
        let shown = self.patch.ready().map(Arc::as_ref);
        if !read.as_ref().is_ok_and(|new| shown == Some(new)) {
            if let Err(error) = &read {
                cx.emit(error.clone());
            }
            self.patch = read.map(Arc::new).into();
            cx.notify();
        }
        if std::mem::take(&mut self.again) {
            self.look(cx);
        }
    }
}
