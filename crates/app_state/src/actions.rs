//! What the user does. Each action is written down first, the journal makes the way to an error of
//! them.

use domain::{
    Backend, ChatOption, Decision, NewThread, PageScope, Profile, ProjectId, Result,
    Thread, ThreadId, WorktreeId, begins_anew,
};
use gpui_kit::{Context, Task};

use crate::AppState;
use crate::data::{Loadable, Panel, View};
use crate::loading::Slot;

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
        if slot == Slot::Threads && self.worktrees(cx).error().is_some() {
            self.retry_worktrees(cx);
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
    pub(crate) fn enter_project(
        &mut self,
        project: ProjectId,
        cx: &mut Context<Self>,
    ) {
        self.data.panel = Panel::Project;
        self.set_view(View::Project);
        self.data.is_sidebar_collapsed = false;
        if self.data.project.as_ref() != Some(&project) {
            self.data.project = Some(project);
            self.data.context = Loadable::Loading;
        }
        self.reload(Slot::Context, cx);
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
                self.note("toggle thread panel", "no thread was opened yet");
            }
        }
    }

    /// Opens the main thread of a worktree. Makes it when there is none.
    pub fn open_worktree(&mut self, worktree: WorktreeId, cx: &mut Context<Self>) {
        self.note("open worktree", &worktree);
        let workspace = self.data.workspace.as_ref().map(|it| it.id.clone());
        let profile = self.data.profile.as_ref().map(|it| it.id.clone());
        let (Some(workspace), Some(profile)) = (workspace, profile) else {
            self.nothing_selected::<Thread>(cx).detach();
            return;
        };
        self.change(
            "The worktree was not opened",
            "worktree_thread",
            format!("{worktree}, profile {profile}"),
            move |backend| backend.worktree_thread(&workspace, &worktree, &profile),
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
            this.reload(Slot::Thread, cx);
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
