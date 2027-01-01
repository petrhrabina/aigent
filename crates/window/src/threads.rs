//! What the window decides about threads: which one is in the panel, what the tools and the user learn of the
//! others, and where they are among the projects and the worktrees.
//!
//! The name of a thread is mostly the first message in it, so it is private and in no log.

use diagnostics::SHOWN;
use futures::future::join_all;
use gpui_kit::{App, AppContext, Context, Entity, Task};
use loadable::Loadable;
use project::{Project, ProjectId};
use settings::Preferences;
use thread::{
    Attention, Error, Event, Place, Profile, Thread, ThreadDetail, ThreadId,
    ThreadStatus, Threads, place,
};
use workspace::{Workspace, WorkspaceId};
use worktree::{Worktree, WorktreeId};

use crate::workspaces::stepped;
use crate::{Notice, NoticeLevel, WindowState};

impl WindowState {
    /// Draws the threads, opens those that were made, and tells how the others go on.
    pub(crate) fn follow_threads(threads: &Entity<Threads>, cx: &mut Context<Self>) {
        cx.observe(threads, |this, _, cx| this.changed(cx)).detach();
        cx.subscribe(threads, |this, _, event, cx| match event {
            Event::Listed => this.keep_thread_selected(cx),
            Event::Changed {
                workspace,
                thread,
                was,
            } => {
                // One that the user has stopped is not done.
                if *was != thread.status && !this.given_up.contains(&thread.id) {
                    this.report_thread(workspace, thread, cx);
                }
            }
            Event::Made { workspace, thread } if !this.data.is_of(workspace) => {
                // The user has left the workspace meanwhile, and finds it there.
                if let Some(desk) = this.data.desk_mut(workspace) {
                    desk.set_thread(thread.id.clone());
                }
            }
            Event::Made { thread, .. } => {
                this.follow(&thread.cwd, cx);
                this.select_thread(thread.id.clone(), cx);
                this.start_thread(thread.id.clone(), cx);
                this.changed(cx);
            }
            // The panel of the thread takes them.
            Event::Said | Event::Returned { .. } => {}
            Event::Incomplete { what, error } => this.report_once(what, error, cx),
            Event::Failed { what, error } => this.report(what, error, cx),
        })
        .detach();
    }

    /// The window shows another workspace, with the thread that was in the panel there. Its Claude does not
    /// start by that.
    pub(crate) fn show_threads(&mut self, cx: &mut Context<Self>) {
        let workspace = self.data.workspace.as_ref().map(|it| it.id.clone());
        if let Some(threads) = &self.threads {
            threads.update(cx, |it, cx| it.show(workspace, cx));
        }
        let Some(shown) = self.data.shown_thread().cloned() else {
            return;
        };
        let list = self.thread_list(cx).and_then(Loadable::ready);
        // A list that is not known yet says later that it is gone.
        if list.is_some_and(|it| it.iter().all(|it| it.id != shown)) {
            self.data.forget_thread();
        } else {
            self.look_at_thread(Some(shown), cx);
        }
    }

    /// Lets the threads of all workspaces be known, not only of the one in sight.
    pub(crate) fn tell_workspaces(&self, cx: &mut Context<Self>) {
        let workspaces = self.workspaces(cx).ready().cloned();
        // A list that cannot be read says nothing about those that are known.
        if let (Some(threads), Some(workspaces)) = (&self.threads, workspaces) {
            threads.update(cx, |it, cx| it.know(workspaces, cx));
        }
    }

    // What there is

    /// The threads with the open conversation. `None` when the window has no Claude.
    #[must_use]
    pub fn threads(&self) -> Option<&Entity<Threads>> {
        self.threads.as_ref()
    }

    /// Whether there is a workspace whose threads can be seen.
    #[must_use]
    pub fn offers_threads(&self) -> bool {
        self.threads.is_some() && self.data.workspace.is_some()
    }

    pub(crate) fn read_threads<'a>(&self, cx: &'a App) -> Option<&'a Threads> {
        Some(self.threads.as_ref()?.read(cx))
    }

    /// The threads of the workspace, the archived ones too. `None` when the window has no Claude.
    #[must_use]
    pub fn thread_list<'a>(
        &self,
        cx: &'a App,
    ) -> Option<&'a Loadable<Vec<Thread>, Error>> {
        self.read_threads(cx).map(Threads::list)
    }

    /// The same, as far as they are loaded.
    #[must_use]
    pub fn all_threads<'a>(&self, cx: &'a App) -> &'a [Thread] {
        let threads = self.read_threads(cx);
        threads.map_or(&[], |it| it.list().items())
    }

    /// The most serious of what the threads of any workspace want the user to know. `None` also before they
    /// are read.
    #[must_use]
    pub fn attention_of(
        &self,
        workspace: &WorkspaceId,
        cx: &App,
    ) -> Option<Attention> {
        self.read_threads(cx)?.attention_of(workspace)
    }

    /// The thread of the workspace with this id.
    #[must_use]
    pub fn find_thread<'a>(&self, id: &ThreadId, cx: &'a App) -> Option<&'a Thread> {
        self.read_threads(cx)?.find(id)
    }

    /// The conversation in the panel, once it is loaded.
    #[must_use]
    pub fn conversation<'a>(&self, cx: &'a App) -> Option<&'a ThreadDetail> {
        self.read_threads(cx)?.detail().ready()
    }

    /// The threads that have a tab, see [`Threads::tabs`].
    #[must_use]
    pub fn thread_tabs<'a>(&self, cx: &'a App) -> Vec<&'a Thread> {
        self.read_threads(cx).map_or_default(Threads::tabs)
    }

    /// The open thread, when Claude works in it.
    #[must_use]
    pub fn working_thread<'a>(&self, cx: &'a App) -> Option<&'a ThreadId> {
        let thread = self.find_thread(self.shown_thread()?, cx)?;
        (thread.status == ThreadStatus::Working).then_some(&thread.id)
    }

    /// The main thread of a worktree under the selected profile.
    #[must_use]
    pub fn main_thread_of<'a>(
        &self,
        worktree: &Worktree,
        cx: &'a App,
    ) -> Option<&'a Thread> {
        self.read_threads(cx)?.main_of(worktree)
    }

    /// The threads that lose something when their Claude ends now. `None` asks about all workspaces.
    #[must_use]
    pub fn busy_threads(
        &self,
        workspace: Option<&WorkspaceId>,
        cx: &App,
    ) -> Vec<Thread> {
        self.read_threads(cx)
            .map_or_default(|it| it.busy(workspace))
    }

    /// The threads and their places. Without the worktrees a place would be wrong, so it waits for both.
    #[must_use]
    pub fn placed_threads<'a>(
        &self,
        cx: &'a App,
    ) -> Loadable<Vec<(&'a Thread, Place)>, Error> {
        let Some(threads) = self.read_threads(cx) else {
            return Loadable::Loading;
        };
        match (threads.list(), self.worktrees(cx)) {
            (Loadable::Failed(error), _) => Loadable::Failed(error.clone()),
            (_, Loadable::Failed(error)) => Loadable::Failed(error.clone().into()),
            (Loadable::Ready(threads), Loadable::Ready(worktrees)) => {
                let placed = threads.iter().map(|it| (it, place(it, worktrees)));
                Loadable::Ready(placed.collect())
            }
            _ => Loadable::Loading,
        }
    }

    /// The threads of a project that are not archived, those outside of its worktrees too.
    #[must_use]
    pub fn threads_of<'a>(
        &self,
        project: &ProjectId,
        cx: &'a App,
    ) -> Vec<(&'a Thread, Place)> {
        let Loadable::Ready(threads) = self.placed_threads(cx) else {
            return Vec::new();
        };
        threads
            .into_iter()
            .filter(|(thread, place)| {
                !thread.archived && place.project() == Some(project)
            })
            .collect()
    }

    /// The project a thread belongs to: by the folder, or else by the link.
    #[must_use]
    pub fn project_of<'a>(
        &self,
        thread: &Thread,
        cx: &'a App,
    ) -> Option<&'a Project> {
        let place = place(thread, self.worktrees(cx).items());
        self.find_project(place.project()?, cx)
    }

    /// The worktree whose main thread this is.
    #[must_use]
    pub fn worktree_of<'a>(
        &self,
        thread: &ThreadId,
        cx: &'a App,
    ) -> Option<&'a Worktree> {
        self.worktrees(cx).items().iter().find(|worktree| {
            self.main_thread_of(worktree, cx)
                .is_some_and(|main| main.id == *thread)
        })
    }

    /// The threads of a project that are not archived and are the main one of no worktree: moved to the
    /// project, from removed worktrees, and older ones from the disk.
    #[must_use]
    pub fn other_threads_of<'a>(
        &self,
        project: &ProjectId,
        cx: &'a App,
    ) -> Vec<(&'a Thread, Place)> {
        let mut threads = self.threads_of(project, cx);
        threads.retain(|(thread, _)| self.worktree_of(&thread.id, cx).is_none());
        threads
    }

    /// How many threads of a project wait for the user.
    #[must_use]
    pub fn waiting_in(&self, project: &ProjectId, cx: &App) -> usize {
        self.threads_of(project, cx)
            .iter()
            .filter(|(thread, _)| thread.status == ThreadStatus::Waiting)
            .count()
    }

    /// For the journal.
    pub(crate) fn threads_snapshot(&self, cx: &App) -> serde_json::Value {
        self.read_threads(cx).map(|it| {
            serde_json::json!({
                "profiles": it.profiles().summary(),
                "profile": it.profile().map(|it| it.id.as_str()),
                "list": it.list().summary(),
                "unread": it.list().items().iter().filter(|it| it.unread).count(),
                "open": it.detail().status(),
            })
        })
        .into()
    }

    // The list

    /// Is called with a new list. At the start it shows the thread that was shown at the end of the last run,
    /// as it is on the disk. Later it leaves one that is gone.
    fn keep_thread_selected(&mut self, cx: &mut Context<Self>) {
        let is_loaded =
            (self.read_threads(cx)).is_some_and(|it| it.list().ready().is_some());
        if !is_loaded {
            return;
        }
        match self.data.selected_thread.clone() {
            Some(id) if self.find_thread(&id, cx).is_none() => {
                self.forget_thread(cx);
            }
            Some(_) => {}
            None => {
                let last = self.data.last_thread.take().map(ThreadId::new);
                let last = last.filter(|id| self.find_thread(id, cx).is_some());
                if let Some(id) = last {
                    self.select_thread(id, cx);
                }
            }
        }
    }

    /// Tells the user about a thread that finished or needs them. The one in the panel is in sight.
    fn report_thread(
        &mut self,
        workspace: &WorkspaceId,
        thread: &Thread,
        cx: &mut Context<Self>,
    ) {
        let (level, title) = match thread.status {
            ThreadStatus::Working => return,
            ThreadStatus::Idle => (NoticeLevel::Success, "The thread is done"),
            ThreadStatus::Waiting => {
                (NoticeLevel::Warning, "The thread waits for you")
            }
            ThreadStatus::Failed => {
                tracing::error!(
                    target: "aigent::thread", thread = thread.id.as_str(),
                    "the thread failed"
                );
                (NoticeLevel::Error, "The thread failed")
            }
        };
        if self.data.shown_thread() == Some(&thread.id) {
            return;
        }
        let shown = self.data.workspace.as_ref().map(|it| &it.id);
        let mut workspaces = self.workspaces(cx).items().iter();
        let other =
            workspaces.find(|it| shown != Some(workspace) && it.id == *workspace);
        let message = match other {
            Some(workspace) => {
                format!("{}, in {}", thread.title, workspace.name)
            }
            None => thread.title.clone(),
        };
        tracing::info!(target: SHOWN, title, ?level, thread = thread.id.as_str());
        cx.emit(Notice {
            level,
            title: title.to_string(),
            message,
        });
    }

    /// The button "Retry" of an error. The place of threads depends on the worktrees too, so the error can be
    /// of both.
    pub fn retry_threads(&mut self, cx: &mut Context<Self>) {
        if self.worktrees(cx).error().is_some() {
            self.retry_worktrees(cx);
        }
        if let Some(threads) = &self.threads {
            threads.update(cx, Threads::retry);
        }
    }

    /// Shows the threads of another configuration of Claude Code.
    pub fn select_profile(&mut self, profile: Profile, cx: &mut Context<Self>) {
        if let Some(threads) = &self.threads {
            threads.update(cx, |it, cx| it.select(profile, cx));
        }
        // The open threads belonged to the previous profile.
        for desk in self.data.desks_mut() {
            desk.forget_thread();
        }
        self.forget_thread(cx);
        self.changed(cx);
    }

    /// Reads the threads of the other workspaces, for the palette. It is done each time that it opens.
    pub fn load_threads_elsewhere(&mut self, cx: &mut Context<Self>) {
        if let Some(threads) = &self.threads {
            threads.update(cx, Threads::look_elsewhere);
        }
    }

    // The thread in the panel

    /// Switches to the workspace and opens its thread.
    pub fn open_thread_in(
        &mut self,
        workspace: Workspace,
        thread: ThreadId,
        cx: &mut Context<Self>,
    ) {
        let id = workspace.id.clone();
        // The one that was in the panel there is not opened first, which would mark it as read.
        if !self.is_leaving()
            && !self.data.is_of(&id)
            && let Some(desk) = self.data.desk_mut(&id)
        {
            desk.set_thread(thread.clone());
        }
        self.select_workspace(workspace, cx);
        // While a question waits for its answer the user stays.
        if self.data.is_of(&id) {
            self.open_thread(thread, cx);
        }
    }

    /// Shows a thread in the panel on the right. The page in the center stays as it is.
    pub fn open_thread(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        self.note("open thread", &thread);
        let listed = self.find_thread(&thread, cx);
        let is_archived = listed.is_some_and(|it| it.archived);
        if let Some(cwd) = listed.map(|it| it.cwd.clone()) {
            self.follow(&cwd, cx);
        }
        self.select_thread(thread.clone(), cx);
        // The first message need not wait then. An archived one is opened to be read.
        if !is_archived {
            self.start_thread(thread, cx);
        }
        self.changed(cx);
    }

    /// A click on the tab of a thread: opens it, and closes the panel when it is already open.
    pub fn toggle_thread(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        if self.data.shown_thread() == Some(&thread) {
            self.close_thread_panel(cx);
        } else {
            self.open_thread(thread, cx);
        }
    }

    /// Opens the thread of the next tab or of the one before. After the last one is the first.
    pub fn step_thread(&mut self, is_next: bool, cx: &mut Context<Self>) {
        self.note("step thread", if is_next { "next" } else { "previous" });
        let tabs = self.thread_tabs(cx);
        let shown = self.data.shown_thread();
        let now = tabs.iter().position(|it| Some(&it.id) == shown);
        let next = stepped(now, tabs.len(), is_next);
        let next = next.filter(|next| Some(*next) != now);
        let next = next.and_then(|it| tabs.get(it)).map(|it| it.id.clone());
        if let Some(next) = next {
            self.open_thread(next, cx);
        }
    }

    /// The thread stays selected, next time the panel shows it again.
    pub fn close_thread_panel(&mut self, cx: &mut Context<Self>) {
        self.note("close thread panel", "");
        self.data.is_thread_open = false;
        self.data.last_thread = None;
        self.look_at_thread(None, cx);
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
        if let Some(threads) = &self.threads {
            threads.update(cx, |it, cx| it.open_worktree(worktree, cx));
        }
    }

    /// Makes a thread in the main folder of the workspace and opens it in the panel. It cannot be made
    /// elsewhere, even when the tools work over a worktree.
    pub fn create_thread(&mut self, cx: &mut Context<Self>) {
        if let Some(threads) = &self.threads {
            threads.update(cx, Threads::add);
        }
    }

    /// Shows the thread in the panel, as it is. Its Claude does not start by that.
    fn select_thread(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        self.data.set_thread(thread.clone());
        self.look_at_thread(Some(thread), cx);
    }

    /// Closes the panel of the thread and forgets which it was.
    pub(crate) fn forget_thread(&mut self, cx: &mut Context<Self>) {
        self.data.forget_thread();
        self.look_at_thread(None, cx);
    }

    fn look_at_thread(&self, thread: Option<ThreadId>, cx: &mut Context<Self>) {
        if let Some(threads) = &self.threads {
            threads.update(cx, |it, cx| it.open(thread, cx));
        }
    }

    fn start_thread(&self, thread: ThreadId, cx: &mut Context<Self>) {
        if let Some(threads) = &self.threads {
            threads.update(cx, |it, cx| it.start(thread, cx));
        }
    }

    /// Saves at once all that waits for its pause, for the end of the application.
    pub fn save_waiting(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let threads = self.threads.as_ref();
        let drafts = threads.map(|it| it.update(cx, |it, cx| it.save_drafts(cx)));
        let mut saves: Vec<_> = drafts.into_iter().collect();
        // Where the shells are is not known any more after their end.
        self.keep_layout(cx);
        saves.push(self.save_layout(cx));
        let preferences = self.preferences.clone();
        let settings = preferences.update(cx, Preferences::write_now);
        saves.push(cx.background_spawn(async move {
            // The window is gone, the call has written it down.
            settings.await;
        }));
        saves.extend(self.end_terminals(cx));
        cx.background_spawn(async move {
            join_all(saves).await;
        })
    }
}
