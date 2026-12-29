//! The list of workspaces and the switch between them.

use std::io;
use std::path::PathBuf;

use domain::{BackendError, Result, ThreadStatus, Workspace, WorkspaceId};
use gpui_kit::{Context, PathPromptOptions, Task};

use crate::data::{Leaving, Loadable, Panel, View};
use crate::loading::Slot;
use crate::{AppState, NoticeLevel, update};

impl AppState {
    pub fn select_workspace(
        &mut self,
        workspace: Workspace,
        cx: &mut Context<Self>,
    ) {
        self.note("select workspace", &workspace.id);
        self.leave(Leaving::Workspace(workspace), cx);
    }

    /// Shows the workspace, or loads it anew when it is the shown one. Then its files stay open.
    pub(crate) fn show_workspace(
        &mut self,
        workspace: Workspace,
        cx: &mut Context<Self>,
    ) {
        let shown = self.data.workspace.as_ref();
        if shown.is_some_and(|it| it.id == workspace.id) {
            let tab = self.data.tab;
            self.leave_workspace();
            self.data.tab = tab;
        } else {
            self.leave_workspace();
            self.forget_tabs();
        }
        self.data.last_workspace = Some(workspace.id.to_string());
        self.data.workspace = Some(workspace);
        for slot in [
            Slot::Projects,
            Slot::Worktrees,
            Slot::Threads,
            Slot::Workflows,
            Slot::Runs,
            Slot::Git,
            Slot::Tasks,
            Slot::CodeProblems,
            Slot::Terminals,
        ] {
            self.reload(slot, cx);
        }
    }

    /// Nothing of the previous workspace may stay in sight, but for its tabs.
    fn leave_workspace(&mut self) {
        self.data.workspace = None;
        self.data.projects = Loadable::Loading;
        self.data.worktrees = Loadable::Loading;
        self.data.threads = Loadable::Loading;
        self.data.workflows = Loadable::Loading;
        self.data.runs = Loadable::Loading;
        self.data.project = None;
        self.data.run = None;
        self.data.run_project = None;
        self.data.run_worktree = None;
        self.set_view(View::Overview);
        if matches!(self.data.panel, Panel::Project | Panel::ProjectPages) {
            self.data.panel = Panel::Main;
        }
        self.forget_thread();
        self.forget_code();
    }

    /// Is called with a new list. At the start it selects the last used workspace, later it takes
    /// over what has changed about the selected one, and leaves it when it is gone.
    pub(crate) fn keep_workspace_selected(&mut self, cx: &mut Context<Self>) {
        let Some(workspaces) = self.data.workspaces.ready() else {
            // A list that cannot be read says nothing about the selected one.
            return;
        };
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
            _ if self.has_unsaved() => {
                tracing::warn!(
                    "the workspace is not in the list, its unsaved files stay"
                );
            }
            Some(next) => self.show_workspace(next, cx),
            None => {
                self.leave_workspace();
                self.forget_tabs();
                self.data.last_workspace = None;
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
                    let error =
                        BackendError::failed("The dialog did not open", cause);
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

    // The backend tells of each change of the list by an event, which loads it again.

    /// Adds the folder as a workspace and switches to it.
    pub fn add_workspace(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        self.note("add workspace", folder.display());
        self.change(
            "The workspace was not added",
            "add_workspace",
            folder.display().to_string(),
            move |backend| backend.add_workspace(&folder),
            |this, workspace, cx| this.leave(Leaving::Workspace(workspace), cx),
            cx,
        )
        .detach();
    }

    pub fn rename_workspace(
        &mut self,
        workspace: WorkspaceId,
        name: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        self.note("rename workspace", format!("{workspace} to {name}"));
        self.change(
            "The workspace was not renamed",
            "rename_workspace",
            format!("{workspace} to {name}"),
            move |backend| backend.rename_workspace(&workspace, &name),
            |_, (), _| {},
            cx,
        )
    }

    /// Takes the workspace out of the list. Its folder and its threads stay on the disk, so only unsaved
    /// files are asked about. While Claude works in it, it is refused: the answer would be cut off.
    pub fn remove_workspace(
        &mut self,
        workspace: WorkspaceId,
        cx: &mut Context<Self>,
    ) {
        self.note("remove workspace", &workspace);
        let mut busy = self.busy_threads(Some(&workspace));
        // What runs in the background, such as a server, is given up with the workspace.
        busy.retain(|it| {
            matches!(it.status, ThreadStatus::Working | ThreadStatus::Waiting)
        });
        if !busy.is_empty() {
            let threads = match busy.len() {
                1 => "a thread".to_string(),
                count => format!("{count} threads"),
            };
            let error = BackendError::refused(format!(
                "Claude works in {threads} of the workspace, stop it first"
            ));
            self.report("The workspace was not removed", &error, cx);
            return;
        }
        self.leave(Leaving::RemovedWorkspace(workspace), cx);
    }

    pub(crate) fn forget_workspace(
        &mut self,
        workspace: WorkspaceId,
        cx: &mut Context<Self>,
    ) {
        self.change(
            "The workspace was not removed",
            "remove_workspace",
            workspace.to_string(),
            move |backend| backend.remove_workspace(&workspace),
            |this, (), cx| {
                this.show(
                    NoticeLevel::Success,
                    "The workspace was removed",
                    "Its folder and its threads stay on the disk as they were."
                        .into(),
                    cx,
                );
            },
            cx,
        )
        .detach();
    }

    /// Moves the workspace by one place in the list, up or down. At the end of the list it stays.
    pub fn move_workspace(
        &mut self,
        workspace: WorkspaceId,
        is_up: bool,
        cx: &mut Context<Self>,
    ) {
        self.note("move workspace", format!("{workspace}, up: {is_up}"));
        let Some(to) = self.data.workspace_neighbour(&workspace, is_up) else {
            return;
        };
        self.change(
            "The workspace was not moved",
            "move_workspace",
            format!("{workspace} to {to}"),
            move |backend| backend.move_workspace(&workspace, to),
            |_, (), _| {},
            cx,
        )
        .detach();
    }
}
