//! What the user does. Each action is written down first, the journal makes the way to an error of
//! them.

use domain::{
    Backend, ChatOptions, NewProject, NewRun, NewThread, Page, PageScope, Profile,
    Project, ProjectId, Result, RunId, Thread, ThreadId, WorkflowId, Workspace,
    Worktree, WorktreeId,
};
use gpui_kit::{Context, Task};

use crate::data::{Loadable, Panel, View};
use crate::loading::Slot;
use crate::{AppState, NoticeLevel};

impl AppState {
    pub fn select_workspace(
        &mut self,
        workspace: Workspace,
        cx: &mut Context<Self>,
    ) {
        self.note("select workspace", &workspace.id);
        self.show_workspace(workspace, cx);
    }

    pub(crate) fn show_workspace(
        &mut self,
        workspace: Workspace,
        cx: &mut Context<Self>,
    ) {
        self.data.workspace = Some(workspace);
        // Nothing of the previous workspace may stay in sight.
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

    pub fn select_profile(&mut self, profile: Profile, cx: &mut Context<Self>) {
        self.note("select profile", &profile.id);
        self.data.profile = Some(profile);
        self.data.threads = Loadable::Loading;
        // The open thread belonged to the previous profile.
        self.forget_thread();
        self.reload(Slot::Threads, cx);
    }

    /// Closes the panel of the thread and forgets what was in it.
    fn forget_thread(&mut self) {
        self.data.selected_thread = None;
        self.data.is_thread_open = false;
        self.data.thread = Loadable::Loading;
        self.data.unseen.clear();
        self.loads.remove(&Slot::Thread);
        self.chat_ticker = None;
    }

    /// Shows a page. That selects its tab too, or the change would not be seen behind a file.
    pub(crate) fn set_view(&mut self, view: View) {
        self.data.view = view;
        self.data.tab = None;
    }

    /// The button "Retry" of an error.
    pub fn retry(&mut self, slot: Slot, cx: &mut Context<Self>) {
        self.note("retry", format!("{slot:?}"));
        // The place of threads depends on the worktrees too, so the error can be of both.
        if slot == Slot::Threads && self.data.worktrees.error().is_some() {
            self.reload(Slot::Worktrees, cx);
        }
        self.reload(slot, cx);
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.data.is_sidebar_collapsed = !self.data.is_sidebar_collapsed;
        self.note("toggle sidebar", self.data.is_sidebar_collapsed);
        self.changed(cx);
    }

    pub fn go_home(&mut self, cx: &mut Context<Self>) {
        self.note("go home", "");
        self.set_view(View::Overview);
        self.data.panel = Panel::Main;
        self.data.project = None;
        self.changed(cx);
    }

    /// Puts something else in the sidebar, such as the tree of files.
    pub fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.note("open panel", format!("{panel:?}"));
        self.data.panel = panel;
        // The main page of the documentation is the overview, but a page that is being read stays.
        let is_reading = match panel {
            Panel::Pages => matches!(
                &self.data.view,
                View::Page {
                    scope: PageScope::Workspace(_),
                    ..
                }
            ),
            Panel::ProjectPages => matches!(
                &self.data.view,
                View::Page {
                    scope: PageScope::Project(_),
                    ..
                }
            ),
            _ => true,
        };
        if !is_reading {
            self.set_view(self.home());
        }
        // Neither the tree nor a project fits into the collapsed sidebar.
        self.data.is_sidebar_collapsed = false;
        self.changed(cx);
    }

    /// The back button of the sidebar.
    pub fn close_panel(&mut self, cx: &mut Context<Self>) {
        self.note("close panel", format!("{:?}", self.data.panel));
        self.data.panel = match self.data.panel {
            Panel::ProjectPages => Panel::Project,
            _ => Panel::Main,
        };
        if self.data.panel == Panel::Main && self.data.project.take().is_some() {
            self.set_view(View::Overview);
        }
        self.changed(cx);
    }

    /// The first page of where the user is now.
    fn home(&self) -> View {
        match self.data.project {
            Some(_) => View::Project,
            None => View::Overview,
        }
    }

    pub fn open_home(&mut self, cx: &mut Context<Self>) {
        self.note("open overview", "");
        self.set_view(self.home());
        self.changed(cx);
    }

    pub fn open_problems(&mut self, cx: &mut Context<Self>) {
        self.note("open problems", "");
        self.set_view(View::Problems);
        self.changed(cx);
    }

    // Projects

    pub fn open_project(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        self.note("open project", &project);
        self.enter_project(project, cx);
        self.changed(cx);
    }

    /// Sets the project and its page at once, before anything is loaded: `reload` tells about the
    /// change, and the history would keep a place "a project with the overview of the workspace",
    /// which does not exist.
    fn enter_project(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        self.data.panel = Panel::Project;
        self.set_view(View::Project);
        self.data.is_sidebar_collapsed = false;
        if self.data.project.as_ref() != Some(&project) {
            self.data.project = Some(project);
            self.data.context = Loadable::Loading;
        }
        self.reload(Slot::Context, cx);
    }

    pub fn create_project(
        &mut self,
        name: String,
        description: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<Project>> {
        self.note("create project", &name);
        let Some(workspace) = self.data.workspace.as_ref().map(|it| it.id.clone())
        else {
            return self.nothing_selected(cx);
        };
        let new = NewProject {
            workspace,
            name,
            description,
        };
        self.change(
            "The project was not created",
            "create_project",
            format!("{new:?}"),
            move |backend| backend.create_project(&new),
            |this, project, cx| {
                this.reload(Slot::Projects, cx);
                // The user could have switched the workspace meanwhile.
                if this.data.workspace.as_ref().map(|it| &it.id)
                    == Some(&project.workspace)
                {
                    this.enter_project(project.id, cx);
                }
            },
            cx,
        )
    }

    pub fn rename_project(
        &mut self,
        project: ProjectId,
        name: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        self.note("rename project", format!("{project} to {name}"));
        self.change(
            "The project was not renamed",
            "rename_project",
            format!("{project} to {name}"),
            move |backend| backend.rename_project(&project, &name),
            |this, (), cx| this.reload(Slot::Projects, cx),
            cx,
        )
    }

    pub fn set_project_archived(
        &mut self,
        project: ProjectId,
        is_archived: bool,
        cx: &mut Context<Self>,
    ) {
        self.note("archive project", format!("{project}, {is_archived}"));
        self.change(
            "The project was not changed",
            "set_project_archived",
            format!("{project}, {is_archived}"),
            move |backend| backend.set_project_archived(&project, is_archived),
            |this, (), cx| this.reload(Slot::Projects, cx),
            cx,
        )
        .detach();
    }

    pub fn add_worktree(
        &mut self,
        project: ProjectId,
        branch: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<Worktree>> {
        self.note("add worktree", format!("{project}, {branch}"));
        self.change(
            "The worktree was not added",
            "add_worktree",
            format!("{project}, {branch}"),
            move |backend| backend.add_worktree(&project, &branch),
            |this, _, cx| this.reload(Slot::Worktrees, cx),
            cx,
        )
    }

    pub fn remove_worktree(&mut self, worktree: WorktreeId, cx: &mut Context<Self>) {
        self.note("remove worktree", &worktree);
        if self.data.run_worktree.as_ref() == Some(&worktree) {
            self.data.run_worktree = None;
        }
        self.change(
            "The worktree was not removed",
            "remove_worktree",
            worktree.to_string(),
            move |backend| backend.remove_worktree(&worktree),
            |this, (), cx| {
                // The threads got a link to the project, so they are loaded too.
                this.reload(Slot::Worktrees, cx);
                this.reload(Slot::Threads, cx);
            },
            cx,
        )
        .detach();
    }

    // Threads

    /// Shows a thread in the panel on the right. The page in the center stays as it is.
    pub fn open_thread(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        self.note("open thread", &thread);
        if let Some(cwd) = self.data.find_thread(&thread).map(|it| it.cwd.clone()) {
            self.follow(&cwd, cx);
        }
        self.select_thread(thread, cx);
    }

    fn select_thread(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        // What the user opened, they have seen.
        self.data.unseen.remove(&thread);
        self.data.selected_thread = Some(thread);
        self.data.is_thread_open = true;
        self.reload(Slot::Thread, cx);
    }

    /// A click on the tab of a thread: opens it, and closes the panel when it is already open.
    pub fn toggle_thread(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        if self.data.shown_thread() == Some(&thread) {
            self.close_thread_panel(cx);
        } else {
            self.open_thread(thread, cx);
        }
    }

    /// The thread stays selected, next time the panel shows it again.
    pub fn close_thread_panel(&mut self, cx: &mut Context<Self>) {
        self.note("close thread panel", "");
        self.data.is_thread_open = false;
        // A conversation that is not seen need not be read. The list still watches its state.
        self.chat_ticker = None;
        self.changed(cx);
    }

    /// Hides the panel, or shows the last open thread in it.
    pub fn toggle_thread_panel(&mut self, cx: &mut Context<Self>) {
        match (self.data.is_thread_open, self.data.selected_thread.clone()) {
            (true, _) => self.close_thread_panel(cx),
            (false, Some(thread)) => self.open_thread(thread, cx),
            (false, None) => {
                self.note("toggle thread panel", "no thread was opened yet")
            }
        }
    }

    /// Opens the main thread of a worktree. Makes it when there is none.
    pub fn open_worktree(&mut self, worktree: WorktreeId, cx: &mut Context<Self>) {
        self.note("open worktree", &worktree);
        let Some(profile) = self.data.profile.as_ref().map(|it| it.id.clone())
        else {
            self.nothing_selected::<Thread>(cx).detach();
            return;
        };
        self.change(
            "The worktree was not opened",
            "worktree_thread",
            format!("{worktree}, profile {profile}"),
            move |backend| backend.worktree_thread(&worktree, &profile),
            Self::show_thread,
            cx,
        )
        .detach();
    }

    /// Opens a thread the backend has just returned. It need not be in the list yet.
    fn show_thread(&mut self, thread: Thread, cx: &mut Context<Self>) {
        if self.data.find_thread(&thread.id).is_none() {
            self.reload(Slot::Threads, cx);
        }
        self.follow(&thread.cwd, cx);
        self.select_thread(thread.id, cx);
    }

    /// Makes a thread in the main folder of the workspace and opens it in the panel. It cannot be
    /// made elsewhere, even when the tools work over a worktree.
    pub fn create_thread(&mut self, cx: &mut Context<Self>) {
        self.note("create thread", "");
        let workspace = self.data.workspace.as_ref().map(|it| it.id.clone());
        let profile = self.data.profile.as_ref().map(|it| it.id.clone());
        let (Some(workspace), Some(profile)) = (workspace, profile) else {
            self.nothing_selected::<Thread>(cx).detach();
            return;
        };
        let new = NewThread { workspace, profile };
        self.change(
            "The thread was not created",
            "create_thread",
            format!("{new:?}"),
            move |backend| backend.create_thread(&new),
            Self::show_thread,
            cx,
        )
        .detach();
    }

    // The conversation

    /// Changes the conversation and loads it again, so the change is seen at once.
    fn change_chat<T: Clone + Send + 'static>(
        &mut self,
        title: &'static str,
        operation: &'static str,
        params: String,
        call: impl FnOnce(&dyn Backend) -> Result<T> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<T>> {
        let reload = |this: &mut Self, _: T, cx: &mut Context<Self>| {
            this.reload(Slot::Thread, cx)
        };
        self.change(title, operation, params, call, reload, cx)
    }

    /// The text of the message is in the log too, the answer could not be repeated without it.
    pub fn send_message(
        &mut self,
        thread: ThreadId,
        text: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        self.note("send message", format!("{thread}: {text}"));
        self.change_chat(
            "The message was not sent",
            "send_message",
            thread.to_string(),
            move |backend| backend.send_message(&thread, &text),
            cx,
        )
    }

    pub fn stop_thread(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        self.note("stop thread", &thread);
        self.change_chat(
            "The thread was not stopped",
            "stop_thread",
            thread.to_string(),
            move |backend| backend.stop_thread(&thread),
            cx,
        )
        .detach();
    }

    pub fn answer_permission(
        &mut self,
        thread: ThreadId,
        is_allowed: bool,
        cx: &mut Context<Self>,
    ) {
        self.note("answer permission", format!("{thread}, {is_allowed}"));
        self.change_chat(
            "The answer was not sent",
            "answer_permission",
            format!("{thread}, {is_allowed}"),
            move |backend| backend.answer_permission(&thread, is_allowed),
            cx,
        )
        .detach();
    }

    pub fn set_chat_options(
        &mut self,
        thread: ThreadId,
        options: ChatOptions,
        cx: &mut Context<Self>,
    ) {
        self.note("change options", format!("{thread}, {options:?}"));
        self.change_chat(
            "The options were not changed",
            "set_chat_options",
            format!("{thread}, {options:?}"),
            move |backend| backend.set_chat_options(&thread, options),
            cx,
        )
        .detach();
    }

    /// Returns the text of a queued message, so that it can be edited.
    pub fn take_queued(
        &mut self,
        thread: ThreadId,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Task<Result<String>> {
        self.note("edit queued message", format!("{thread}, {index}"));
        self.change_chat(
            "The message was not taken back",
            "take_queued",
            format!("{thread}, {index}"),
            move |backend| backend.take_queued(&thread, index),
            cx,
        )
    }

    // The archive and moving

    pub fn set_thread_archived(
        &mut self,
        thread: ThreadId,
        is_archived: bool,
        cx: &mut Context<Self>,
    ) {
        self.note("archive thread", format!("{thread}, {is_archived}"));
        self.change(
            "The thread was not changed",
            "set_thread_archived",
            format!("{thread}, {is_archived}"),
            move |backend| backend.set_thread_archived(&thread, is_archived),
            |this, (), cx| this.reload(Slot::Threads, cx),
            cx,
        )
        .detach();
    }

    /// Moves a thread to a project, `None` returns it to the workspace.
    pub fn assign_thread(
        &mut self,
        thread: ThreadId,
        project: Option<ProjectId>,
        cx: &mut Context<Self>,
    ) {
        self.note("move thread", format!("{thread} to {project:?}"));
        self.change(
            "The thread was not moved",
            "assign_thread",
            format!("{thread} to {project:?}"),
            move |backend| backend.assign_thread(&thread, project.as_ref()),
            |this, (), cx| this.reload(Slot::Threads, cx),
            cx,
        )
        .detach();
    }

    // Documentation and files

    pub fn open_page(
        &mut self,
        scope: PageScope,
        page: Page,
        cx: &mut Context<Self>,
    ) {
        self.note("open page", format!("{scope:?} {}", page.id));
        self.set_view(View::Page {
            scope,
            id: page.id,
            title: page.title,
        });
        self.reload(Slot::Page, cx);
    }

    // Workflows

    pub fn open_workflow(&mut self, workflow: WorkflowId, cx: &mut Context<Self>) {
        self.note("open workflow", &workflow);
        self.show_workflow(workflow);
        self.changed(cx);
    }

    /// Prepares a run over the project the user is in, or else over the first one.
    pub(crate) fn show_workflow(&mut self, workflow: WorkflowId) {
        let is_known = |id: &&ProjectId| {
            self.data.find_project(id).is_some_and(|it| !it.archived)
        };
        let project = self
            .data
            .project
            .as_ref()
            .filter(is_known)
            .or(self.data.run_project.as_ref().filter(is_known))
            .cloned()
            .or_else(|| {
                let mut projects = self.data.projects.items().iter();
                projects.find(|it| !it.archived).map(|it| it.id.clone())
            });
        if self.data.run_project != project {
            self.data.run_worktree = None;
            self.data.run_project = project;
        }
        self.set_view(View::Workflow(workflow));
        self.data.run = self.last_run();
        if self.data.run_worktree.is_none() {
            self.data.run_worktree = self.default_worktree();
        }
    }

    /// The run of the open workflow over the selected project that is not archived.
    fn last_run(&self) -> Option<RunId> {
        let View::Workflow(workflow) = &self.data.view else {
            return None;
        };
        let runs = self.data.runs_of(self.data.run_project.as_ref()?);
        let run = runs
            .into_iter()
            .find(|run| !run.archived && run.workflow.id == *workflow);
        run.map(|run| run.id.clone())
    }

    fn default_worktree(&self) -> Option<WorktreeId> {
        let worktrees = self.data.worktrees_of(self.data.run_project.as_ref()?);
        let worktree = worktrees.into_iter().find(|it| !it.missing);
        worktree.map(|it| it.id.clone())
    }

    pub fn select_run_project(
        &mut self,
        project: ProjectId,
        cx: &mut Context<Self>,
    ) {
        self.note("select project of the run", &project);
        self.data.run_project = Some(project);
        self.data.run_worktree = self.default_worktree();
        self.data.run = self.last_run();
        self.changed(cx);
    }

    /// `None` is the main folder of the workspace.
    pub fn select_run_worktree(
        &mut self,
        worktree: Option<WorktreeId>,
        cx: &mut Context<Self>,
    ) {
        self.note("select worktree of the run", format!("{worktree:?}"));
        self.data.run_worktree = worktree;
        self.changed(cx);
    }

    pub fn open_run(&mut self, id: RunId, cx: &mut Context<Self>) {
        self.note("open run", &id);
        let Some(run) = self.data.find_run(&id).cloned() else {
            tracing::error!(run = id.as_str(), "the opened run is not loaded");
            self.show(
                NoticeLevel::Error,
                "The run cannot be opened",
                format!("The run {id} is not loaded"),
                cx,
            );
            return;
        };
        self.set_view(View::Workflow(run.workflow.id.clone()));
        self.data.run_project = Some(run.project);
        self.data.run_worktree = run.worktree;
        self.data.run = Some(id);
        self.changed(cx);
    }

    pub fn start_run(&mut self, cx: &mut Context<Self>) {
        let (View::Workflow(workflow), Some(project)) =
            (self.data.view.clone(), self.data.run_project.clone())
        else {
            self.nothing_selected::<()>(cx).detach();
            return;
        };
        let new = NewRun {
            workflow,
            project,
            worktree: self.data.run_worktree.clone(),
        };
        self.note("start run", format!("{new:?}"));
        self.change(
            "The workflow was not started",
            "start_run",
            format!("{new:?}"),
            move |backend| backend.start_run(&new),
            |this, run, cx| {
                this.data.run = Some(run);
                this.reload(Slot::Runs, cx);
            },
            cx,
        )
        .detach();
    }

    pub fn stop_run(&mut self, run: RunId, cx: &mut Context<Self>) {
        self.note("stop run", &run);
        self.change(
            "The run was not stopped",
            "stop_run",
            run.to_string(),
            move |backend| backend.stop_run(&run),
            |this, (), cx| this.reload(Slot::Runs, cx),
            cx,
        )
        .detach();
    }

    pub fn archive_run(&mut self, run: RunId, cx: &mut Context<Self>) {
        self.note("archive run", &run);
        self.change(
            "The run was not archived",
            "archive_run",
            run.to_string(),
            move |backend| backend.archive_run(&run),
            |this, (), cx| {
                this.data.run = None;
                this.reload(Slot::Runs, cx);
            },
            cx,
        )
        .detach();
    }

    /// An action that makes no sense without a selected workspace, profile or project.
    pub(crate) fn nothing_selected<T: Clone + Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Task<Result<T>> {
        self.change(
            "Nothing is selected",
            "check_selection",
            String::new(),
            |_| {
                Err(domain::BackendError::refused(
                    "Choose a workspace, a profile and a project first",
                ))
            },
            |_, _, _| {},
            cx,
        )
    }
}
