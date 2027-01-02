//! What the window decides about terminals: when the bottom panel is seen, over which folder a new one
//! is, and what would be lost with one. The terminals themselves are in [`Terminals`].

use std::path::PathBuf;

use diagnostics::Failure;
use gpui_kit::{App, Context, Entity, Task};
use terminal::{Event, Id, Place, Terminals};

use crate::WindowState;
use crate::data::{Leaving, RunningProgram};

impl WindowState {
    /// Joins the terminals to the window.
    pub(crate) fn follow_terminals(
        terminals: &Entity<Terminals>,
        cx: &mut Context<Self>,
    ) {
        cx.observe(terminals, |this, _, cx| this.changed(cx))
            .detach();
        cx.subscribe(terminals, |this, _, event, cx| match event {
            Event::NotOpened(error) => {
                this.report(
                    "The terminal was not opened",
                    error as &dyn Failure,
                    cx,
                );
            }
            Event::Emptied(workspace) => {
                let shown = this.data.workspace.as_ref().map(|it| &it.id);
                if shown == Some(workspace) {
                    this.data.is_bottom_open = false;
                    this.changed(cx);
                }
            }
            Event::Moved => this.keep_layout(cx),
            Event::PathClicked { path, line, column } => {
                this.open_path(path, *line, *column, cx);
            }
            // Only the workbench knows whether the user is in the terminal.
            Event::CommandEnded { .. } | Event::NotificationAsked { .. } => {}
        })
        .detach();
    }

    /// All open terminals. `None` when the window has no shells.
    #[must_use]
    pub fn terminals(&self) -> Option<&Entity<Terminals>> {
        self.terminals.as_ref()
    }

    /// Whether a terminal can be opened now.
    #[must_use]
    pub fn offers_terminals(&self) -> bool {
        self.terminals.is_some() && self.data.workspace.is_some()
    }

    /// Whether the bottom panel is drawn. A workspace that has no terminal has nothing to show in it, and
    /// the panel comes back with one that has.
    #[must_use]
    pub fn is_bottom_seen(&self, cx: &App) -> bool {
        let terminals = self.terminals.as_ref().map(|it| it.read(cx));
        self.data.is_bottom_open
            && terminals.zip(self.data.workspace.as_ref()).is_some_and(
                |(terminals, workspace)| {
                    terminals.of(&workspace.id).next().is_some()
                        || terminals.saved(&workspace.id).is_some()
                },
            )
    }

    /// The terminal of the shown workspace the user was in last.
    #[must_use]
    pub fn selected_terminal(&self, cx: &App) -> Option<Id> {
        let workspace = &self.data.workspace.as_ref()?.id;
        self.terminals.as_ref()?.read(cx).selected(workspace)
    }

    /// Shows or hides the bottom panel. The first opening makes a terminal.
    pub fn toggle_bottom(&mut self, cx: &mut Context<Self>) {
        self.data.is_bottom_open = !self.is_bottom_seen(cx);
        self.note("toggle bottom panel", self.data.is_bottom_open);
        if self.data.is_bottom_open && !self.is_bottom_seen(cx) {
            self.start_terminal(None, None, cx);
        }
        self.changed(cx);
    }

    /// Shows the terminal, of whatever workspace it is. Returns whether it is in sight: it can be closed
    /// by now, and while a question waits for its answer the workspace does not change.
    pub fn go_to_terminal(&mut self, id: Id, cx: &mut Context<Self>) -> bool {
        self.note("go to terminal", id);
        let Some(terminals) = self.terminals.clone() else {
            return false;
        };
        let place = terminals.read(cx).find(id).map(|it| it.place.clone());
        let Some(Place { workspace, .. }) = place else {
            return false;
        };
        terminals.update(cx, |it, cx| it.select(id, cx));
        let is_shown = |this: &Self| {
            this.data
                .workspace
                .as_ref()
                .is_some_and(|it| it.id == workspace)
        };
        if !is_shown(self) {
            let known = self.workspaces(cx).items().iter();
            let found = known.clone().find(|it| it.id == workspace).cloned();
            if let Some(found) = found {
                self.select_workspace(found, cx);
            }
        }
        if !is_shown(self) {
            return false;
        }
        self.data.is_bottom_open = true;
        self.changed(cx);
        true
    }

    /// A new shell in `folder`, or without it in the folder that the tools work over. `None` when no
    /// workspace is selected.
    pub fn open_terminal(
        &mut self,
        folder: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Option<Id> {
        self.note("open terminal", "");
        self.start_terminal(folder, None, cx)
    }

    pub(crate) fn start_terminal(
        &mut self,
        folder: Option<PathBuf>,
        task: Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<Id> {
        let workspace = self.data.workspace.as_ref().map(|it| it.id.clone());
        let (Some(workspace), Some(cwd)) = (workspace, self.data.cwd()) else {
            self.nothing_selected(cx);
            return None;
        };
        let terminals = self.terminals.clone()?;
        self.data.is_bottom_open = true;
        let place = Place {
            workspace,
            folder: folder.unwrap_or_else(|| cwd.clone()),
            cwd,
        };
        let id = terminals.update(cx, |it, cx| it.open(place, task, cx));
        self.changed(cx);
        Some(id)
    }

    /// Closes the terminal. When a program runs in it, the user is asked first.
    pub fn close_terminal(&mut self, id: Id, cx: &mut Context<Self>) {
        self.note("close terminal", id);
        self.leave(Leaving::Terminal(id), cx);
    }

    /// Whatever runs in it ends.
    pub(crate) fn end_terminal(&mut self, id: Id, cx: &mut Context<Self>) {
        if let Some(terminals) = &self.terminals {
            terminals.update(cx, |it, cx| it.close(id, cx));
        }
    }

    /// The terminals that it closes.
    pub(crate) fn terminals_closed_by(
        &self,
        leaving: &Leaving,
        cx: &App,
    ) -> Vec<Id> {
        let Some(terminals) = &self.terminals else {
            return Vec::new();
        };
        let terminals = terminals.read(cx);
        match leaving {
            Leaving::Terminal(id) => vec![*id],
            Leaving::Window => terminals.all().iter().map(|it| it.id).collect(),
            Leaving::RemovedWorkspace(id) => {
                let gone = self.workspaces(cx).items().iter();
                let gone = gone.filter(|it| it.id == *id || it.owner() == id);
                gone.flat_map(|it| terminals.of(&it.id))
                    .map(|it| it.id)
                    .collect()
            }
            Leaving::RemovedWorktree(it) => {
                let mut closed = terminals.inside(&it.workspace.cwd, cx);
                // The shell can be elsewhere by now.
                let own = terminals.of(&it.workspace.id).map(|it| it.id);
                for terminal in own {
                    if !closed.contains(&terminal) {
                        closed.push(terminal);
                    }
                }
                closed
            }
            Leaving::Tab(_) => Vec::new(),
        }
    }

    /// The programs that it would end, but for those the user has given up.
    pub(crate) fn programs_ended_by(
        &self,
        leaving: &Leaving,
        cx: &App,
    ) -> Vec<RunningProgram> {
        let closed = self.terminals_closed_by(leaving, cx).into_iter();
        let closed = closed.filter(|id| !self.given_up_terminals.contains(id));
        let running = closed.filter_map(|terminal| {
            let open = self.terminals.as_ref()?.read(cx).find(terminal)?;
            let name = open.terminal.read(cx).running()?;
            Some(RunningProgram { terminal, name })
        });
        running.collect()
    }

    /// Ends all of them, at the end of the application. Each task is done when nothing of it runs.
    pub(crate) fn end_terminals(&mut self, cx: &mut Context<Self>) -> Vec<Task<()>> {
        let terminals = self.terminals.as_ref();
        terminals.map_or_default(|it| it.update(cx, Terminals::end))
    }

    /// For the journal of problems.
    pub(crate) fn terminals_snapshot(&self, cx: &App) -> serde_json::Value {
        let open = self.terminals.as_ref().map_or_default(|it| {
            let open = it.read(cx).all().iter();
            open.map(|it| it.id.to_string()).collect::<Vec<_>>()
        });
        let selected = self.selected_terminal(cx).map(|it| it.to_string());
        serde_json::json!({ "open": open, "selected": selected })
    }
}
