//! All terminals that are open. How they stand next to each other is up to the view, here it is only
//! kept for the next start.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use diagnostics::{Call, note};
use gpui_kit::{AppContext, Context, Entity, EventEmitter, Subscription, Task};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use workspace::WorkspaceId;

use crate::{Error, Phase, Program, Shells, Size, Start, Terminal, TerminalEvent};

/// Which terminal it is, in one run of the application.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Id(usize);

impl fmt::Display for Id {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Where a terminal is to be.
#[derive(Clone, Debug)]
pub struct Place {
    /// The workspace whose panel it is in.
    pub workspace: WorkspaceId,
    /// The main folder or the worktree it is opened over.
    pub cwd: PathBuf,
    /// Where its shell begins.
    pub folder: PathBuf,
}

/// A terminal of any workspace. Its program goes on while another workspace is shown.
pub struct OpenTerminal {
    /// Its name for the others.
    pub id: Id,
    /// Its screen and its program.
    pub terminal: Entity<Terminal>,
    /// Where it was opened.
    pub place: Place,
    _watch: Subscription,
}

/// How the terminals of a workspace stood, for the next start.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    /// In the shape of the view. It names the terminals by their ids of that time.
    pub panels: Value,
    /// The folders of the shells by those ids. A task is not here, it does not run again by itself.
    pub folders: BTreeMap<String, PathBuf>,
}

/// What the terminals say. That one came, went or was selected is only a `notify`.
#[derive(Clone, Debug)]
pub enum Event {
    /// A program was not started.
    NotOpened(Error),
    /// The last terminal of the workspace was closed.
    Emptied(WorkspaceId),
    /// The view has another order of the terminals. Nothing is to be drawn.
    Moved,
    /// A command of a shell has ended, or a task.
    CommandEnded {
        /// In which one.
        terminal: Id,
        /// `None` when it is not known, or after a signal.
        code: Option<i32>,
        /// How long it ran.
        took: Duration,
    },
    /// A program wants the user to be told this, wherever they are. The texts are its own, so they can
    /// be anything.
    NotificationAsked {
        /// In which one it runs.
        terminal: Id,
        /// Can be empty.
        title: String,
        /// The text.
        body: String,
    },
    /// The user has clicked in one of them on the path of a file that is on the disk.
    PathClicked {
        /// The whole one.
        path: PathBuf,
        /// The line that was written with it, from one.
        line: Option<usize>,
        /// The column that was written with it, from one.
        column: Option<usize>,
    },
}

/// The terminals of all workspaces.
pub struct Terminals {
    shells: Arc<dyn Shells>,
    /// In the order they were opened.
    open: Vec<OpenTerminal>,
    /// The one the user was in last, in each workspace that has some.
    selected: HashMap<WorkspaceId, Id>,
    /// How they stand, by the id of the workspace.
    layouts: BTreeMap<String, Layout>,
    /// The number of the last one.
    last: usize,
}

impl EventEmitter<Event> for Terminals {}

impl Terminals {
    /// `layouts` are those of the last start, by the id of the workspace.
    #[must_use]
    pub fn new(shells: Arc<dyn Shells>, layouts: BTreeMap<String, Layout>) -> Self {
        Self {
            shells,
            open: Vec::new(),
            selected: HashMap::new(),
            layouts,
            last: 0,
        }
    }

    // What there is

    /// The terminal, unless it was closed.
    #[must_use]
    pub fn find(&self, id: Id) -> Option<&OpenTerminal> {
        self.open.iter().find(|it| it.id == id)
    }

    /// All of them, in the order they were opened.
    #[must_use]
    pub fn all(&self) -> &[OpenTerminal] {
        &self.open
    }

    /// Those of a workspace, in the order they were opened.
    pub fn of(
        &self,
        workspace: &WorkspaceId,
    ) -> impl DoubleEndedIterator<Item = &OpenTerminal> {
        let open = self.open.iter();
        open.filter(move |it| it.place.workspace == *workspace)
    }

    /// The terminal of the workspace the user was in last.
    #[must_use]
    pub fn selected(&self, workspace: &WorkspaceId) -> Option<Id> {
        self.selected.get(workspace).copied()
    }

    /// How the terminals of the workspace stood, when they are not open yet.
    #[must_use]
    pub fn saved(&self, workspace: &WorkspaceId) -> Option<&Layout> {
        let is_open = self.of(workspace).next().is_some();
        let saved = self.layouts.get(workspace.as_str());
        saved.filter(|saved| !is_open && !saved.folders.is_empty())
    }

    /// Those that were opened over the folder or have their shell in it now.
    pub fn inside(&self, folder: &Path, cx: &gpui_kit::App) -> Vec<Id> {
        // A command can have taken the shell there, and one that came back after a start is of the main
        // folder.
        let is_inside = |it: &&OpenTerminal| {
            it.place.cwd == folder
                || it.terminal.read(cx).folder().starts_with(folder)
        };
        let inside = self.open.iter().filter(is_inside);
        inside.map(|it| it.id).collect()
    }

    // What the user does

    /// Opens a shell, or a task of the Taskfile. Its program starts once [`Self::fit`] says how big it
    /// is.
    pub fn open(
        &mut self,
        place: Place,
        task: Option<String>,
        cx: &mut Context<Self>,
    ) -> Id {
        self.last += 1;
        let id = Id(self.last);
        let terminal = cx.new(|_| Terminal::new(place.folder.clone(), task));
        let watch = cx.subscribe(&terminal, move |this, _, event, cx| match event {
            TerminalEvent::Ended => this.ended(id, cx),
            TerminalEvent::PathClicked { path, line, column } => {
                cx.emit(Event::PathClicked {
                    path: path.clone(),
                    line: *line,
                    column: *column,
                });
            }
            TerminalEvent::CommandEnded { code, took } => {
                cx.emit(Event::CommandEnded {
                    terminal: id,
                    code: *code,
                    took: *took,
                });
            }
            TerminalEvent::NotificationAsked { title, body } => {
                cx.emit(Event::NotificationAsked {
                    terminal: id,
                    title: title.clone(),
                    body: body.clone(),
                });
            }
            // Who shows the terminal takes the others.
            _ => {}
        });
        self.selected.insert(place.workspace.clone(), id);
        self.open.push(OpenTerminal {
            id,
            terminal,
            place,
            _watch: watch,
        });
        cx.notify();
        id
    }

    /// The place of the terminal on the screen has this size. The first time its program starts, which
    /// is `shell` or the login shell.
    pub fn fit(
        &mut self,
        id: Id,
        size: Size,
        shell: Option<Program>,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.find(id) else {
            return;
        };
        let terminal = open.terminal.clone();
        let is_first = terminal.update(cx, |terminal, _| terminal.resize(size));
        if !is_first {
            return;
        }
        let start = Start {
            cwd: open.place.cwd.clone(),
            folder: open.place.folder.clone(),
            task: terminal.read(cx).task().map(str::to_string),
            shell,
            does_cursor_blink: terminal.read(cx).options().does_cursor_blink,
            size,
        };
        let shells = self.shells.clone();
        let params = format!("{id}: {} {:?}", start.cwd.display(), start.task);
        let opening = cx.background_spawn(async move {
            Call::new("terminal", "open_terminal", &params)
                .observe(|| shells.open(&start))
        });
        cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let told = this.update(cx, |_, cx| match opened {
                // One that was closed meanwhile ends here, with its last owner.
                Ok(opened) => {
                    terminal.update(cx, |it, cx| it.opened(opened, cx));
                }
                Err(error) => {
                    let reason = error.to_string();
                    terminal.update(cx, |it, cx| it.failed(reason, cx));
                    cx.emit(Event::NotOpened(error));
                }
            });
            if told.is_err() {
                tracing::debug!("a terminal was opened after the window was closed");
            }
        })
        .detach();
    }

    /// A shell that the user has ended closes. Another one stays with what it has printed, and the view
    /// says how it ended.
    fn ended(&mut self, id: Id, cx: &mut Context<Self>) {
        let Some(open) = self.find(id) else {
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
            self.close(id, cx);
        }
        cx.notify();
    }

    /// The user has come to the terminal.
    pub fn select(&mut self, id: Id, cx: &mut Context<Self>) {
        let Some(open) = self.find(id) else {
            return;
        };
        let workspace = open.place.workspace.clone();
        if self.selected.insert(workspace, id) != Some(id) {
            note("select terminal", id);
            cx.notify();
        }
    }

    /// Closes the terminal, whatever runs in it ends. The user was asked before.
    pub fn close(&mut self, id: Id, cx: &mut Context<Self>) {
        let Some(index) = self.open.iter().position(|it| it.id == id) else {
            return;
        };
        let workspace = self.open.remove(index).place.workspace;
        let next = self.of(&workspace).last().map(|it| it.id);
        match next {
            Some(next) if self.selected(&workspace) == Some(id) => {
                self.selected.insert(workspace, next);
            }
            Some(_) => {}
            None => {
                self.selected.remove(&workspace);
                self.layouts.remove(workspace.as_str());
                cx.emit(Event::Emptied(workspace));
            }
        }
        cx.notify();
    }

    /// The workspace is gone, and with it how its terminals stood.
    pub fn forget(&mut self, workspace: &WorkspaceId) {
        self.layouts.remove(workspace.as_str());
    }

    /// Ends all of them, at the end of the application. Each task is done when nothing of it runs.
    pub fn end(&mut self, cx: &mut Context<Self>) -> Vec<Task<()>> {
        let open = self.open.iter();
        open.map(|it| it.terminal.update(cx, Terminal::close))
            .collect()
    }

    // The layout

    /// The view has another order of the terminals.
    pub fn set_panels(
        &mut self,
        workspace: &WorkspaceId,
        panels: Value,
        cx: &mut Context<Self>,
    ) {
        if self.of(workspace).next().is_none() {
            return;
        }
        let layout = self.layouts.entry(workspace.to_string()).or_default();
        layout.panels = panels;
        cx.emit(Event::Moved);
    }

    /// How they all stand, by the id of the workspace. The folders are those where the shells are now, a
    /// command can have taken them elsewhere.
    #[must_use]
    pub fn layouts(&self, cx: &gpui_kit::App) -> BTreeMap<String, Layout> {
        let mut layouts = self.layouts.clone();
        for (workspace, layout) in &mut layouts {
            let mut open = self
                .open
                .iter()
                .filter(|it| it.place.workspace.as_str() == workspace)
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
        layouts
    }
}
