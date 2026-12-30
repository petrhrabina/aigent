//! The tasks of the folder that the tools work over.

use std::path::PathBuf;
use std::sync::Arc;

use diagnostics::Call;
use gpui_kit::{AppContext, Context, EventEmitter};
use loadable::{Listing, Loadable};

use crate::{Error, Task, Tasks};

/// What went wrong with the tasks.
#[derive(Clone, Debug)]
pub enum Event {
    /// There are none, and why.
    Failed(Error),
    /// Some can be missing in the list, and why.
    Incomplete(Error),
}

/// The tasks of one folder. That they are others is a `notify`.
pub struct Taskfile {
    source: Arc<dyn Tasks>,
    tasks: Loadable<Vec<Task>, Error>,
    reading: Option<gpui_kit::Task<()>>,
}

impl EventEmitter<Event> for Taskfile {}

impl Taskfile {
    /// Over no folder yet, see [`Self::show`].
    #[must_use]
    pub fn new(source: Arc<dyn Tasks>) -> Self {
        Self {
            source,
            tasks: Loadable::Ready(Vec::new()),
            reading: None,
        }
    }

    /// The tasks in the order of the program.
    #[must_use]
    pub fn tasks(&self) -> &Loadable<Vec<Task>, Error> {
        &self.tasks
    }

    /// The tools work over another folder now, `None` has no tasks.
    pub fn show(&mut self, cwd: Option<PathBuf>, cx: &mut Context<Self>) {
        cx.notify();
        self.reading = None;
        let Some(cwd) = cwd else {
            self.tasks = Loadable::Ready(Vec::new());
            return;
        };
        self.tasks = Loadable::Loading;
        let source = self.source.clone();
        let reading = cx.background_spawn(async move {
            Call::new("taskfile", "tasks", &cwd.display().to_string())
                .observe(|| source.tasks(&cwd))
        });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            let told = this.update(cx, |this, cx| this.on_read(read, cx));
            if told.is_err() {
                tracing::trace!("tasks were read after the window was closed");
            }
        }));
    }

    fn on_read(
        &mut self,
        read: Result<Listing<Task, Error>, Error>,
        cx: &mut Context<Self>,
    ) {
        self.reading = None;
        self.tasks = match read {
            Ok(Listing { items, problems }) => {
                for problem in problems {
                    cx.emit(Event::Incomplete(problem));
                }
                Loadable::Ready(items)
            }
            Err(error) => {
                cx.emit(Event::Failed(error.clone()));
                Loadable::Failed(error)
            }
        };
        cx.notify();
    }
}
