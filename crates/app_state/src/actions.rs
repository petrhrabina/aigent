//! What the user does. Each action is written down first, the journal makes the way to an error of
//! them.

use domain::{
    Backend, ChatOption, Decision, NewProject, NewRun, NewThread, NewWorktree, Page,
    PageScope, Profile, Project, ProjectId, Result, RunId, Thread, ThreadId,
    WorkflowId, Worktree, WorktreeId, begins_anew,
};
use gpui_kit::{Context, Task};

use crate::changes::HOOKS;
use crate::data::{Leaving, Loadable, Panel, RemovedWorktree, View};
use crate::loading::Slot;
use crate::{AppState, NoticeLevel, update};

impl AppState {
    pub fn select_profile(&mut self, profile: Profile, cx: &mut Context<Self>) {
        self.note("select profile", &profile.id);
        self.data.profile = Some(profile);
        self.data.threads = Loadable::Loading;
        // The open thread belonged to the previous profile.
        self.forget_thread();
        self.reload(Slot::Threads, cx);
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

    pub fn describe_project(
        &mut self,
        project: ProjectId,
        description: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        self.note("describe project", &project);
        self.change(
            "The description was not changed",
            "describe_project",
            project.to_string(),
            move |backend| backend.describe_project(&project, &description),
            |this, (), cx| this.reload(Slot::Projects, cx),
            cx,
        )
    }

    /// It takes as long as the hooks of the repository do, the rest of the window works meanwhile.
    pub fn add_worktree(
        &mut self,
        new: NewWorktree,
        cx: &mut Context<Self>,
    ) -> Task<Result<Worktree>> {
        self.note("add worktree", format!("{new:?}"));
        self.change_within(
            HOOKS,
            "The worktree was not added",
            "add_worktree",
            format!("{new:?}"),
            move |backend| backend.add_worktree(&new),
            |this, _, cx| this.reload(Slot::Worktrees, cx),
            cx,
        )
    }

    /// Puts a worktree in a project, `None` takes it out of its own. Its threads go with it.
    pub fn assign_worktree(
        &mut self,
        worktree: WorktreeId,
        project: Option<ProjectId>,
        cx: &mut Context<Self>,
    ) {
        self.note("move worktree", format!("{worktree} to {project:?}"));
        self.change(
            "The worktree was not moved",
            "assign_worktree",
            format!("{worktree} to {project:?}"),
            move |backend| backend.assign_worktree(&worktree, project.as_ref()),
            |this, (), cx| this.reload(Slot::Worktrees, cx),
            cx,
        )
        .detach();
    }

    /// Asks the user with what would be lost, and then removes it.
    pub fn remove_worktree(&mut self, worktree: WorktreeId, cx: &mut Context<Self>) {
        self.note("remove worktree", &worktree);
        let is_on_its_way = self.data.removed_worktrees.contains(&worktree);
        let worktree = self.data.find_worktree(&worktree).cloned();
        if let Some(worktree) = worktree.filter(|_| !is_on_its_way) {
            let agreed = None;
            let removed = RemovedWorktree { worktree, agreed };
            self.leave(Leaving::RemovedWorktree(removed), cx);
        }
    }

    /// The user has agreed. The tools leave it first, so that nothing starts there again.
    pub(crate) fn delete_worktree(
        &mut self,
        removed: RemovedWorktree,
        cx: &mut Context<Self>,
    ) {
        let Some((loss, with_branch)) = removed.agreed else {
            tracing::error!("a worktree is not removed before the user is asked");
            return;
        };
        let id = removed.worktree.id;
        if self.data.run_worktree.as_ref() == Some(&id) {
            self.data.run_worktree = None;
        }
        if self.data.root.as_ref() == Some(&id) {
            self.set_root(None, cx);
        }
        self.data.removed_worktrees.push(id.clone());
        self.changed(cx);

        let has_files = !loss.files.is_empty();
        let ended = self.change_within(
            HOOKS,
            "The worktree was not removed",
            "remove_worktree",
            format!("{id}, with its branch: {with_branch}"),
            {
                let id = id.clone();
                move |backend| backend.remove_worktree(&id, &loss, with_branch)
            },
            move |this, (), cx| {
                let message = match has_files {
                    true => "What was in its changed files is in the trash.",
                    false => "Its threads stay.",
                };
                let title = "The worktree was removed";
                this.show(NoticeLevel::Success, title, message.into(), cx);
            },
            cx,
        );
        cx.spawn(async move |this, cx| {
            // A failure was told, and git can have done a part of it.
            let is_removed = ended.await.is_ok();
            tracing::debug!(is_removed, "the removal of a worktree has ended");
            update(&this, cx, |this, cx| {
                this.data.removed_worktrees.retain(|it| *it != id);
                this.forget_given_up();
                // The threads belong elsewhere without it.
                this.reload(Slot::Worktrees, cx);
                this.reload(Slot::Threads, cx);
            });
        })
        .detach();
    }

    // Threads

    /// Shows a thread in the panel on the right. The page in the center stays as it is.
    pub fn open_thread(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        self.note("open thread", &thread);
        if let Some(cwd) = self.data.find_thread(&thread).map(|it| it.cwd.clone()) {
            self.follow(&cwd, cx);
        }
        let mut threads = self.data.threads.items().iter();
        let is_archived = threads.any(|it| it.id == thread && it.archived);
        self.select_thread(thread.clone(), cx);
        // The first message need not wait then. An archived one is opened to be read.
        if !is_archived {
            self.start_thread(thread, cx);
        }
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
        self.hide_thread();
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
        self.put_thread(&thread);
        self.follow(&thread.cwd, cx);
        self.select_thread(thread.id.clone(), cx);
        self.start_thread(thread.id, cx);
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

    /// The text of the message is private, so the log has only its length. A command that begins another
    /// conversation, such as `/clear`, opens a new thread, and this one stays as it is.
    pub fn send_message(
        &mut self,
        thread: ThreadId,
        text: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        self.note("send message", format!("{thread}, {} bytes", text.len()));
        if begins_anew(&text) {
            self.keep_draft(thread, String::new(), cx);
            self.create_thread(cx);
            return Task::ready(Ok(()));
        }
        self.drop_draft(&thread);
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

    /// What Claude asks and what the user answers is private, the log has only the kind of the answer.
    pub fn answer_request(
        &mut self,
        thread: ThreadId,
        request: String,
        decision: Decision,
        cx: &mut Context<Self>,
    ) {
        let kind = match &decision {
            Decision::Allow => "allow",
            Decision::AllowAlways => "allow for good",
            Decision::Deny(reason) if reason.is_empty() => "deny",
            Decision::Deny(_) => "deny with a reason",
            Decision::Answers(_) => "answers",
        };
        self.note("answer Claude", format!("{thread}, {kind}"));
        self.change_chat(
            "The answer was not sent",
            "answer_request",
            format!("{thread}, {kind}"),
            move |backend| backend.answer_request(&thread, &request, &decision),
            cx,
        )
        .detach();
    }

    pub fn set_chat_option(
        &mut self,
        thread: ThreadId,
        option: ChatOption,
        cx: &mut Context<Self>,
    ) {
        let params = format!("{thread}, {option:?}");
        self.note("change options", &params);
        self.change_chat(
            "The choice does not hold",
            "set_chat_option",
            params,
            move |backend| backend.set_chat_option(&thread, &option),
            cx,
        )
        .detach();
    }

    // The queue

    /// Takes a message out of the queue and returns its text, so that it can be edited.
    pub fn take_queued(
        &mut self,
        thread: ThreadId,
        message: u64,
        cx: &mut Context<Self>,
    ) -> Task<Result<String>> {
        let params = format!("{thread}, {message}");
        self.note("take queued message", &params);
        self.change_chat(
            "The message was not taken back",
            "take_queued",
            params,
            move |backend| backend.take_queued(&thread, message),
            cx,
        )
    }

    pub fn raise_queued(
        &mut self,
        thread: ThreadId,
        message: u64,
        cx: &mut Context<Self>,
    ) {
        let params = format!("{thread}, {message}");
        self.note("raise queued message", &params);
        self.change_chat(
            "The message was not moved",
            "raise_queued",
            params,
            move |backend| backend.raise_queued(&thread, message),
            cx,
        )
        .detach();
    }

    /// Sends a message of the queue at once. An answer that is being written ends by it.
    pub fn send_queued(
        &mut self,
        thread: ThreadId,
        message: u64,
        cx: &mut Context<Self>,
    ) {
        let params = format!("{thread}, {message}");
        self.note("send queued message", &params);
        self.change_chat(
            "The message was not sent",
            "send_queued",
            params,
            move |backend| backend.send_queued(&thread, message),
            cx,
        )
        .detach();
    }

    // The archive and moving

    /// The backend tells of the new name by an event.
    pub fn rename_thread(
        &mut self,
        thread: ThreadId,
        title: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        self.note("rename thread", &thread);
        self.change(
            "The thread was not renamed",
            "rename_thread",
            thread.to_string(),
            move |backend| backend.rename_thread(&thread, &title),
            |_, (), _| {},
            cx,
        )
    }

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
            input: None,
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
