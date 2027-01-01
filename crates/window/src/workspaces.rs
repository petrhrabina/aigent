//! The list of workspaces and the switch between them.

use std::io;
use std::path::PathBuf;
use thread::Threads;

use gpui_kit::{App, AppContext, Context, Entity, PathPromptOptions, Task};
use workspace::{Error, Event, Workspace, WorkspaceId, Workspaces};

use loadable::Loadable;

use crate::data::Leaving;
use crate::{NoticeLevel, WindowState, update};

/// The index after this one or before it, around at the ends. Without one it begins at the nearer end.
pub(crate) fn stepped(
    now: Option<usize>,
    count: usize,
    is_next: bool,
) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (now, is_next) {
        (Some(now), true) if now < last => now + 1,
        (Some(now), false) if now > 0 => now - 1,
        (_, true) => 0,
        (_, false) => last,
    })
}

impl WindowState {
    /// Draws the list, and does what its changes mean for the window.
    pub(crate) fn follow_workspaces(
        workspaces: &Entity<Workspaces>,
        cx: &mut Context<Self>,
    ) {
        cx.observe(workspaces, |this, _, cx| this.changed(cx))
            .detach();
        cx.subscribe(workspaces, |this, _, event, cx| match event {
            Event::Listed => {
                this.keep_workspace_selected(cx);
                this.tell_workspaces(cx);
            }
            Event::Added(workspace) => {
                this.switch_to(workspace.clone(), cx);
            }
            Event::Removed(workspace) => this.on_removed(workspace.clone(), cx),
            Event::Failed { what, error } => this.report(what, error, cx),
        })
        .detach();
    }

    /// All workspaces, in the order of the user.
    #[must_use]
    pub fn workspaces<'a>(
        &self,
        cx: &'a App,
    ) -> &'a Loadable<Vec<Workspace>, Error> {
        self.workspaces.read(cx).list()
    }

    /// Whether the workspace can move up or down in the list.
    #[must_use]
    pub fn can_move_workspace(
        &self,
        workspace: &WorkspaceId,
        is_up: bool,
        cx: &App,
    ) -> bool {
        let workspaces = self.workspaces.read(cx);
        workspaces.neighbour(workspace, is_up).is_some()
    }

    /// Reads the list again after a failure, and looks whether a folder that was missing is there.
    pub fn retry_workspaces(&mut self, cx: &mut Context<Self>) {
        self.workspaces.update(cx, Workspaces::retry);
    }

    /// Works over another workspace. The one of now stays as it is until the user returns to it.
    pub fn select_workspace(
        &mut self,
        workspace: Workspace,
        cx: &mut Context<Self>,
    ) {
        self.note("select workspace", &workspace.id);
        self.switch_to(workspace, cx);
    }

    /// To the next workspace of the list or to the one before. After the last one is the first.
    pub fn step_workspace(&mut self, is_next: bool, cx: &mut Context<Self>) {
        self.note("step workspace", if is_next { "next" } else { "previous" });
        let shown = self.data.workspace.as_ref().map(|it| &it.id);
        let workspaces = self.workspaces(cx).items();
        let now = workspaces.iter().position(|it| Some(&it.id) == shown);
        let next = stepped(now, workspaces.len(), is_next);
        let next = next.filter(|next| Some(*next) != now);
        if let Some(next) = next.and_then(|it| workspaces.get(it)).cloned() {
            self.select_workspace(next, cx);
        }
    }

    /// Shows the workspace, unless the user has to answer a question about the one of now.
    fn switch_to(&mut self, workspace: Workspace, cx: &mut Context<Self>) {
        if self.is_leaving() {
            tracing::debug!("the workspace stays until a question has its answer");
            return;
        }
        self.show_workspace(workspace, cx);
    }

    /// Shows the workspace as it was left, or loads it anew when it is the shown one. Then only its files
    /// stay open.
    pub(crate) fn show_workspace(
        &mut self,
        workspace: Workspace,
        cx: &mut Context<Self>,
    ) {
        self.data.last_workspace = Some(workspace.id.to_string());
        self.data.go_to(Some(workspace));
        self.work_over_desk(cx);
    }

    /// The parts of the application work over what is in sight now.
    fn work_over_desk(&mut self, cx: &mut Context<Self>) {
        self.is_travelling = false;
        self.forget_places(cx);
        self.show_projects(cx);
        self.show_workflows(cx);
        self.show_changes(cx);
        self.forget_search(cx);
        self.show_tasks(cx);
        self.show_files(cx);
        self.show_threads(cx);
        // The language servers have to know of its folders before its files ask them.
        self.changed(cx);
        let workspace = self.data.workspace.as_ref();
        if workspace.is_some_and(|it| !it.missing) {
            self.load_tab(cx);
        }
    }

    /// Is called with a new list. At the start it selects the last used workspace, later it takes
    /// over what has changed about those that are open, and leaves one that is gone.
    pub(crate) fn keep_workspace_selected(&mut self, cx: &mut Context<Self>) {
        let Some(workspaces) = self.workspaces.read(cx).list().ready().cloned()
        else {
            // A list that cannot be read says nothing about the selected one.
            return;
        };
        self.renew_parked(&workspaces, cx);
        let shown = self.data.workspace.as_ref();
        let wanted = match shown {
            Some(shown) => Some(shown.id.as_str()),
            None => self.data.last_workspace.as_deref(),
        };
        let found = workspaces.iter().find(|it| Some(it.id.as_str()) == wanted);
        let next = found.or(workspaces.first()).cloned();
        let is_same = |next: &Workspace| {
            shown.is_some_and(|it| it.id == next.id && it.missing == next.missing)
        };
        let is_shown = |next: &Workspace| shown.is_some_and(|it| it.id == next.id);
        match next {
            // A new name does not throw away what is open.
            Some(next) if is_same(&next) => self.data.workspace = Some(next),
            // Its folder has gone or come back.
            Some(next) if is_shown(&next) => {
                self.show_workspace(next, cx);
                self.look_at_files(cx);
            }
            // The user is asked before a workspace is removed, so nobody should come here.
            _ if shown.is_some_and(|it| self.would_lose(&it.id, cx)) => {
                tracing::warn!(
                    "the workspace is not in the list, its unsaved files stay"
                );
            }
            Some(next) => self.show_workspace(next, cx),
            None => {
                self.data.last_workspace = None;
                self.data.go_to(None);
                self.work_over_desk(cx);
            }
        }
        self.forget_gone(&workspaces, cx);
    }

    /// The workspaces out of sight can have another name, and their folder can have gone or come back.
    fn renew_parked(&mut self, workspaces: &[Workspace], cx: &mut Context<Self>) {
        let mut has_moved = false;
        for desk in &mut self.data.parked {
            let known = desk.workspace.as_mut();
            if let Some(known) = known
                && let Some(now) = workspaces.iter().find(|it| it.id == known.id)
            {
                has_moved |= known.missing != now.missing;
                known.clone_from(now);
            }
        }
        if has_moved {
            self.look_at_files(cx);
        }
    }

    /// Drops all that was kept of the workspaces that are not in the list. One with a text that is nowhere else
    /// stays: the user was not asked about it, and is at the end of the window.
    fn forget_gone(&mut self, workspaces: &[Workspace], cx: &mut Context<Self>) {
        let is_here = |id: &str| workspaces.iter().any(|it| it.id.as_str() == id);
        self.data.left.retain(|id, _| is_here(id));
        let parked = self.data.parked.iter();
        let gone = parked.filter_map(|it| it.workspace.as_ref());
        let gone = gone.filter(|it| !is_here(it.id.as_str()));
        // One after another: two of them can have the same text.
        for workspace in gone.map(|it| it.id.clone()).collect::<Vec<_>>() {
            if self.would_lose(&workspace, cx) {
                tracing::warn!(
                    workspace = workspace.as_str(),
                    "a workspace out of sight is not in the list, its unsaved files stay"
                );
                continue;
            }
            for tab in self.data.take_parked(&workspace) {
                self.close_unheld(&tab, cx);
            }
        }
    }

    /// Lets the user choose a folder in the dialog of the system and adds it.
    pub fn choose_workspace(&mut self, cx: &mut Context<Self>) {
        self.note("choose workspace", "");
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            let folder = match chosen.await {
                Ok(Ok(folders)) => folders.and_then(|it| it.into_iter().next()),
                Ok(Err(error)) => {
                    let cause = io::Error::other(format!("{error:#}"));
                    let error = crate::Error::NoDialog(cause.into());
                    tracing::error!(
                        error = &error as &dyn std::error::Error,
                        "a folder cannot be chosen"
                    );
                    update(&this, cx, |this, cx| {
                        this.report("A folder cannot be chosen", &error, cx);
                    });
                    None
                }
                Err(_) => {
                    tracing::debug!("the dialog ended without an answer");
                    None
                }
            };
            if let Some(folder) = folder {
                update(&this, cx, |this, cx| this.add_workspace(folder, cx));
            }
        })
        .detach();
    }

    /// Adds the folder as a workspace and switches to it.
    pub fn add_workspace(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        self.workspaces.update(cx, |it, cx| it.add(folder, cx));
    }

    /// Gives it another name, the folder stays.
    pub fn rename_workspace(
        &mut self,
        workspace: WorkspaceId,
        name: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), Error>> {
        self.workspaces
            .update(cx, |it, cx| it.rename(workspace, name, cx))
    }

    /// Takes the workspace out of the list. Its folder and its threads stay on the disk, so only unsaved
    /// files, the threads where Claude works and the runs of workflows are asked about.
    pub fn remove_workspace(
        &mut self,
        workspace: WorkspaceId,
        cx: &mut Context<Self>,
    ) {
        self.note("remove workspace", &workspace);
        self.leave(Leaving::RemovedWorkspace(workspace), cx);
    }

    /// What the user has agreed to, or what needs no question.
    pub(crate) fn forget_workspace(
        &mut self,
        workspace: WorkspaceId,
        cx: &mut Context<Self>,
    ) {
        self.workspaces
            .update(cx, |it, cx| it.remove(workspace, cx));
    }

    fn on_removed(&mut self, workspace: Workspace, cx: &mut Context<Self>) {
        if let Some(terminals) = &self.terminals {
            terminals.update(cx, |it, _| it.forget(&workspace.id));
        }
        if let Some(workflows) = &self.workflows {
            workflows.read(cx).forget(&workspace.id);
        }
        let folders = self.folders.clone();
        let threads = self.read_threads(cx).map(Threads::conversations);
        cx.background_spawn(async move {
            if let Some(threads) = threads {
                threads.forget(&workspace.id);
            }
            folders.forget(&workspace.cwd);
        })
        .detach();
        Self::show(
            NoticeLevel::Success,
            "The workspace was removed",
            "Its folder and its threads stay on the disk as they were.".into(),
            cx,
        );
    }

    /// Moves the workspace by one place in the list, up or down. At the end of the list it stays.
    pub fn move_workspace(
        &mut self,
        workspace: WorkspaceId,
        is_up: bool,
        cx: &mut Context<Self>,
    ) {
        self.workspaces
            .update(cx, |it, cx| it.shift(workspace, is_up, cx));
    }
}
