//! What the window decides about the tasks of a Taskfile: over which folder they are, and how they run.

use gpui_kit::{App, Context, Entity};
use taskfile::{Event, Task, Taskfile};

use crate::WindowState;

impl WindowState {
    /// Draws the tasks and tells of what is wrong with them.
    pub(crate) fn follow_tasks(tasks: &Entity<Taskfile>, cx: &mut Context<Self>) {
        cx.observe(tasks, |this, _, cx| this.changed(cx)).detach();
        cx.subscribe(tasks, |this, _, event, cx| match event {
            Event::Failed(error) => this.report("Cannot load: tasks", error, cx),
            Event::Incomplete(error) => this.report_once("tasks", error, cx),
        })
        .detach();
    }

    /// Whether there is a folder whose tasks can be run.
    #[must_use]
    pub fn offers_tasks(&self) -> bool {
        let workspace = self.data.workspace.as_ref();
        self.tasks.is_some() && workspace.is_some_and(|it| !it.missing)
    }

    /// The tasks of the folder that the tools work over.
    #[must_use]
    pub fn tasks<'a>(&self, cx: &'a App) -> &'a [Task] {
        let tasks = self.tasks.as_ref();
        tasks.map_or(&[], |it| it.read(cx).tasks().items())
    }

    /// The tools work over another folder.
    pub(crate) fn show_tasks(&mut self, cx: &mut Context<Self>) {
        let cwd = self.data.cwd().filter(|_| self.offers_tasks());
        if let Some(tasks) = &self.tasks {
            tasks.update(cx, |tasks, cx| tasks.show(cwd, cx));
        }
    }

    /// Runs a task in a new terminal.
    pub fn run_task(&mut self, task: String, cx: &mut Context<Self>) {
        self.note("run task", &task);
        self.start_terminal(None, Some(task), cx);
    }
}
