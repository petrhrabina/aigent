//! The terminals of the bottom panel and the tasks that run in them. How they stand next to each other
//! is up to the view, here it is only kept for the next start.

use std::path::PathBuf;

use domain::{NewTerminal, TerminalId, TerminalSize, WorkspaceId};
use gpui_kit::{AppContext, Context, Task};
use serde_json::Value;
use terminal::{Phase, Terminal, TerminalEvent};

use crate::data::{Leaving, OpenTerminal, RunningProgram, TerminalLayout};
use crate::loading::observe;
use crate::{AppState, update};

impl AppState {
    /// Shows or hides the bottom panel. The first opening makes a terminal.
    pub fn toggle_bottom(&mut self, cx: &mut Context<Self>) {
        self.data.is_bottom_open = !self.data.is_bottom_open;
        self.note("toggle bottom panel", self.data.is_bottom_open);
        let shown = self.data.workspace.as_ref().map(|it| it.id.clone());
        let is_empty = shown.is_some_and(|id| {
            self.data.terminals_of(&id).next().is_none()
                && self.saved_terminals(&id).is_none()
        });
        if self.data.is_bottom_open && is_empty {
            self.start_terminal(None, None, cx);
        }
        self.changed(cx);
    }

    /// A new shell in `folder`, or without it in the folder that the tools work over. `None` when no
    /// workspace is selected.
    pub fn open_terminal(
        &mut self,
        folder: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Option<TerminalId> {
        self.note("open terminal", "");
        self.start_terminal(folder, None, cx)
    }

    /// Runs a task of the Taskfile in a new terminal.
    pub fn run_task(&mut self, task: String, cx: &mut Context<Self>) {
        self.note("run task", &task);
        self.start_terminal(None, Some(task), cx);
    }

    fn start_terminal(
        &mut self,
        folder: Option<PathBuf>,
        task: Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<TerminalId> {
        let workspace = self.data.workspace.as_ref().map(|it| it.id.clone());
        let (Some(workspace), Some(cwd)) = (workspace, self.data.cwd()) else {
            self.nothing_selected::<()>(cx).detach();
            return None;
        };
        self.data.is_bottom_open = true;
        let folder = folder.unwrap_or_else(|| cwd.clone());
        let id = self.add_terminal(workspace, cwd, folder, task, cx);
        self.changed(cx);
        Some(id)
    }

    /// A shell in the place of one from the last start.
    pub fn restore_terminal(
        &mut self,
        workspace: WorkspaceId,
        folder: PathBuf,
        cx: &mut Context<Self>,
    ) -> Option<TerminalId> {
        let mut workspaces = self.data.workspaces.items().iter();
        let cwd = workspaces.find(|it| it.id == workspace)?.cwd.clone();
        Some(self.add_terminal(workspace, cwd, folder, None, cx))
    }

    /// Its program starts once the view says how big it is.
    fn add_terminal(
        &mut self,
        workspace: WorkspaceId,
        cwd: PathBuf,
        folder: PathBuf,
        task: Option<String>,
        cx: &mut Context<Self>,
    ) -> TerminalId {
        self.next_terminal += 1;
        let id = TerminalId::new(self.next_terminal.to_string());
        let terminal = cx.new(|_| Terminal::new(folder.clone(), task));
        let watch = cx.subscribe(&terminal, {
            let id = id.clone();
            move |this, _, event: &TerminalEvent, cx| {
                if *event == TerminalEvent::Ended {
                    this.terminal_ended(&id, cx);
                }
            }
        });
        self.data.terminals.push(OpenTerminal {
            id: id.clone(),
            workspace,
            terminal,
            cwd,
            folder,
            _watch: watch,
        });
        self.data.terminal = Some(id.clone());
        id
    }

    /// The place of the terminal on the screen has this size. The first time its program starts.
    pub fn fit_terminal(
        &mut self,
        id: &TerminalId,
        size: TerminalSize,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.data.find_terminal(id) else {
            return;
        };
        let terminal = open.terminal.clone();
        let is_first = terminal.update(cx, |terminal, _| terminal.resize(size));
        if !is_first {
            return;
        }
        let new = NewTerminal {
            cwd: open.cwd.clone(),
            folder: open.folder.clone(),
            task: terminal.read(cx).task().map(str::to_string),
            size,
        };
        let backend = self.backend.clone();
        let params = format!("{id}: {} {:?}", new.cwd.display(), new.task);
        let opening = cx.background_spawn(async move {
            observe(backend.as_ref(), "open_terminal", &params, false, |it| {
                it.open_terminal(&new)
            })
        });
        cx.spawn(async move |this, cx| {
            let opened = opening.await;
            update(&this, cx, |this, cx| {
                match opened {
                    // One that was closed meanwhile ends here, with its last owner.
                    Ok(opened) => {
                        terminal.update(cx, |it, cx| it.opened(opened, cx));
                    }
                    Err(error) => {
                        let reason = error.message.clone();
                        terminal.update(cx, |it, cx| it.failed(reason, cx));
                        this.report("The terminal was not opened", &error, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// A shell that the user has ended closes. Another one stays with what it has printed, and the view
    /// says how it ended.
    fn terminal_ended(&mut self, id: &TerminalId, cx: &mut Context<Self>) {
        let Some(open) = self.data.find_terminal(id) else {
            return;
        };
        let terminal = open.terminal.read(cx);
        let phase = terminal.phase().clone();
        tracing::info!(terminal = %id, ?phase, "a terminal has ended");
        let is_done = matches!(phase, Phase::Ended(Some(_)))
            && terminal.task().is_none()
            && terminal.has_input();
        if let Phase::Failed(reason) = &phase {
            tracing::error!(terminal = %id, reason, "a terminal does not run");
        }
        if is_done {
            self.remove_terminal(id, cx);
        }
        self.changed(cx);
    }

    /// The user has come to the terminal.
    pub fn select_terminal(&mut self, id: &TerminalId, cx: &mut Context<Self>) {
        if self.data.terminal.as_ref() != Some(id) {
            self.note("select terminal", id);
            self.data.terminal = Some(id.clone());
            self.changed(cx);
        }
    }

    /// Closes the terminal. When a program runs in it, the user is asked first.
    pub fn close_terminal(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        self.note("close terminal", &id);
        self.leave(Leaving::Terminal(id), cx);
    }

    /// Whatever runs in it ends.
    pub(crate) fn remove_terminal(
        &mut self,
        id: &TerminalId,
        cx: &mut Context<Self>,
    ) {
        let terminals = &mut self.data.terminals;
        let Some(index) = terminals.iter().position(|it| it.id == *id) else {
            return;
        };
        let removed = terminals.remove(index);
        if self.data.terminal.as_ref() == Some(id) {
            let next = self.data.terminals_of(&removed.workspace).last();
            self.data.terminal = next.map(|it| it.id.clone());
        }
        if self.data.terminals_of(&removed.workspace).next().is_none() {
            let layouts = &mut self.data.terminal_layouts;
            layouts.remove(removed.workspace.as_str());
            let shown = self.data.workspace.as_ref().map(|it| &it.id);
            if shown == Some(&removed.workspace) {
                self.data.is_bottom_open = false;
            }
        }
        self.changed(cx);
    }

    /// Another workspace is shown, with the terminal that was opened there last.
    pub(crate) fn select_last_terminal(&mut self) {
        let shown = self.data.workspace.as_ref().map(|it| it.id.clone());
        let last = shown.and_then(|id| {
            let last = self.data.terminals_of(&id).last();
            last.map(|it| it.id.clone())
        });
        self.data.terminal = last;
    }

    /// The terminals that it closes.
    pub(crate) fn terminals_closed_by(
        &self,
        leaving: &Leaving,
        cx: &Context<Self>,
    ) -> Vec<TerminalId> {
        let is_closed = |it: &&OpenTerminal| match leaving {
            Leaving::Terminal(id) => it.id == *id,
            Leaving::Window => true,
            Leaving::RemovedWorkspace(id) => it.workspace == *id,
            Leaving::RemovedWorktree(it_goes) => {
                let folder = &it_goes.worktree.cwd;
                // A command can have taken the shell there, and one that came back after a start is of
                // the main folder.
                it.cwd == *folder
                    || it.terminal.read(cx).folder().starts_with(folder)
            }
            // They go on when the window shows something else.
            Leaving::Tab(_) | Leaving::Workspace(_) => false,
        };
        let closed = self.data.terminals.iter().filter(is_closed);
        closed.map(|it| it.id.clone()).collect()
    }

    /// The programs that it would end, but for those the user has given up.
    pub(crate) fn programs_ended_by(
        &self,
        leaving: &Leaving,
        cx: &Context<Self>,
    ) -> Vec<RunningProgram> {
        let closed = self.terminals_closed_by(leaving, cx).into_iter();
        let closed = closed.filter(|id| !self.given_up_terminals.contains(id));
        let running = closed.filter_map(|terminal| {
            let open = self.data.find_terminal(&terminal)?;
            let name = open.terminal.read(cx).running()?;
            Some(RunningProgram { terminal, name })
        });
        running.collect()
    }

    /// Ends all of them, at the end of the application. Each task is done when nothing of it runs.
    pub(crate) fn end_terminals(&mut self, cx: &mut Context<Self>) -> Vec<Task<()>> {
        let terminals = self.data.terminals.iter();
        terminals
            .map(|it| it.terminal.update(cx, |terminal, _| terminal.close()))
            .collect()
    }

    // The layout

    /// How the terminals of the workspace stood, when they are not open yet.
    #[must_use]
    pub fn saved_terminals(
        &self,
        workspace: &WorkspaceId,
    ) -> Option<&TerminalLayout> {
        let is_open = self.data.terminals_of(workspace).next().is_some();
        let saved = self.data.terminal_layouts.get(workspace.as_str());
        saved.filter(|saved| !is_open && !saved.folders.is_empty())
    }

    /// The view has another order of the terminals.
    pub fn set_terminal_panels(
        &mut self,
        workspace: &WorkspaceId,
        panels: Value,
        cx: &mut Context<Self>,
    ) {
        if self.data.terminals_of(workspace).next().is_none() {
            return;
        }
        let layouts = &mut self.data.terminal_layouts;
        layouts.entry(workspace.to_string()).or_default().panels = panels;
        self.keep_layout(cx);
    }

    /// Looks where the shells are now, a command can have taken them elsewhere.
    pub(crate) fn look_at_folders(&mut self, cx: &Context<Self>) {
        for (workspace, layout) in &mut self.data.terminal_layouts {
            let terminals = self.data.terminals.iter();
            let mut open = terminals
                .filter(|it| it.workspace.as_str() == workspace)
                .peekable();
            // Those that were not shown since the start stay as they were.
            if open.peek().is_none() {
                continue;
            }
            let shells = open.filter_map(|it| {
                let terminal = it.terminal.read(cx);
                let is_shell = terminal.task().is_none();
                is_shell.then(|| (it.id.to_string(), terminal.folder()))
            });
            layout.folders = shells.collect();
        }
    }

    /// The folder of the terminal now, for another one next to it.
    #[must_use]
    pub fn terminal_folder(
        &self,
        id: &TerminalId,
        cx: &Context<Self>,
    ) -> Option<PathBuf> {
        let open = self.data.find_terminal(id)?;
        Some(open.terminal.read(cx).folder())
    }
}
