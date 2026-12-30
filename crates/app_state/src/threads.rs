//! The list of threads and how it follows the backend, the drafts of messages, and the thread that comes
//! back after a restart. The conversation in the panel is in `conversation.rs`.
//!
//! The name of a thread is mostly the first message in it, so it is private and in no log.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::time::Duration;

use diagnostics::SHOWN;
use domain::{
    Backend, ClaudeState, Feature, Listing, Result, Thread, ThreadId, ThreadStatus,
    Workspace, WorkspaceId,
};
use futures::future::join_all;
use gpui_kit::{AppContext, Context, EventEmitter, Task};
use settings::Preferences;

use crate::data::Loadable;
use crate::loading::Slot;
use crate::{AppState, Notice, NoticeLevel, observe, update};

/// The pause after a key before the message that is being written is kept.
const DRAFT_DELAY: Duration = Duration::from_millis(500);

/// Claude has ended before it took the message, so its text goes back to the field.
pub struct MessageReturned {
    pub thread: ThreadId,
    pub text: String,
}

impl EventEmitter<MessageReturned> for AppState {}

/// The messages that are being written and wait for their pause.
#[derive(Default)]
pub(crate) struct Drafts(HashMap<ThreadId, (String, Task<()>)>);

impl AppState {
    // The list

    pub(crate) fn load_threads(&mut self, cx: &mut Context<Self>) {
        let workspace = self.data.workspace.as_ref().map(|it| it.id.clone());
        let profile = self.data.profile.as_ref().map(|it| it.id.clone());
        let (Some(id), Some(profile)) = (workspace, profile) else {
            return;
        };
        if self.data.threads.error().is_some() {
            self.data.threads = Loadable::Loading;
        }
        let done = |this: &mut Self,
                    result: Result<Listing<Thread>>,
                    cx: &mut Context<Self>| {
            let threads = result.map(|listing| {
                this.report_partial("threads", &listing.problems, cx);
                listing.items
            });
            this.data.threads = this.loadable("threads", threads, cx);
            this.keep_thread_selected(cx);
        };
        self.load(
            Slot::Threads,
            "threads",
            format!("{id}, profile {profile}"),
            false,
            move |backend| backend.threads(&id, &profile),
            done,
            cx,
        );
    }

    /// Is called with a new list. At the start it shows the thread that was shown at the end of the last
    /// run, as it is on the disk. Later it leaves one that is gone.
    fn keep_thread_selected(&mut self, cx: &mut Context<Self>) {
        if self.data.threads.ready().is_none() {
            return;
        }
        match self.data.selected_thread.clone() {
            Some(id) if self.data.find_thread(&id).is_none() => self.forget_thread(),
            Some(_) => {}
            None => {
                let last = self.data.last_thread.take().map(ThreadId::new);
                let last = last.filter(|id| self.data.find_thread(id).is_some());
                if let Some(id) = last {
                    self.select_thread(id, cx);
                }
            }
        }
    }

    /// Puts the thread into the list, in place of what was known of it.
    pub(crate) fn put_thread(&mut self, thread: &Thread) {
        let Loadable::Ready(threads) = &mut self.data.threads else {
            return;
        };
        match threads.iter_mut().find(|it| it.id == thread.id) {
            Some(listed) if listed == thread => return,
            Some(listed) => *listed = thread.clone(),
            None => threads.push(thread.clone()),
        }
        threads.sort_by_key(|it| Reverse(it.modified));
    }

    /// The backend says that a thread is another now, of any workspace.
    pub(crate) fn on_thread_listed(
        &mut self,
        workspace: &WorkspaceId,
        thread: &Thread,
        was: ThreadStatus,
        cx: &mut Context<Self>,
    ) {
        let shown = self.data.workspace.as_ref().map(|it| &it.id);
        let profile = self.data.profile.as_ref().map(|it| &it.id);
        let is_here = shown == Some(workspace) && profile == Some(&thread.profile);
        if is_here {
            self.put_thread(thread);
        }
        // One that the user has stopped is not done.
        if was != thread.status && !self.given_up.contains(&thread.id) {
            self.report_thread(workspace, thread, is_here, cx);
        }
        self.changed(cx);
    }

    /// Tells the user about a thread that finished or needs them. The one in the panel is in sight.
    fn report_thread(
        &mut self,
        workspace: &WorkspaceId,
        thread: &Thread,
        is_here: bool,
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
        let mut workspaces = self.data.workspaces.items().iter();
        let other = workspaces.find(|it| !is_here && it.id == *workspace);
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

    /// The threads of the other workspaces, for the palette. They are read each time it opens.
    pub fn load_threads_elsewhere(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = self.data.profile.as_ref().map(|it| it.id.clone())
        else {
            return;
        };
        let shown = self.data.workspace.as_ref().map(|it| it.id.clone());
        let mut others = self.data.workspaces.items().to_vec();
        others.retain(|it| Some(&it.id) != shown.as_ref());
        if others.is_empty() || !self.offers(Feature::Threads) {
            self.data.threads_elsewhere.clear();
            return;
        }
        let call = move |backend: &dyn Backend| {
            let mut listing = Listing::default();
            for workspace in others {
                match backend.threads(&workspace.id, &profile) {
                    Ok(threads) => {
                        listing.problems.extend(threads.problems);
                        listing.items.push((workspace, threads.items));
                    }
                    // The threads of the others are of use without them.
                    Err(error) => listing.problems.push(error),
                }
            }
            Ok(listing)
        };
        let done = |this: &mut Self,
                    result: Result<Listing<(Workspace, Vec<Thread>)>>,
                    cx: &mut Context<Self>| {
            if let Ok(listing) = result {
                this.report_partial("threads", &listing.problems, cx);
                this.data.threads_elsewhere = listing.items;
            }
        };
        let params = String::new();
        let slot = Slot::ThreadsElsewhere;
        self.load(slot, "threads_elsewhere", params, false, call, done, cx);
    }

    /// Switches to the workspace and opens its thread.
    pub fn open_thread_in(
        &mut self,
        workspace: Workspace,
        thread: ThreadId,
        cx: &mut Context<Self>,
    ) {
        let id = workspace.id.clone();
        self.select_workspace(workspace, cx);
        // The user can be asked about unsaved files first, and stay.
        if self.data.workspace.as_ref().is_some_and(|it| it.id == id) {
            self.open_thread(thread, cx);
        }
    }

    /// The threads that lose something when their Claude ends now: the answer that is being written, a
    /// command that runs. `None` asks about all workspaces.
    #[must_use]
    pub fn busy_threads(&self, workspace: Option<&WorkspaceId>) -> Vec<Thread> {
        let busy = self.backend.busy_threads().into_iter();
        busy.filter(|(of, _)| workspace.is_none_or(|it| it == of))
            .map(|(_, thread)| thread)
            .collect()
    }

    // The selected thread

    /// Shows the thread in the panel, as it is. Its Claude does not start by that.
    pub(crate) fn select_thread(
        &mut self,
        thread: ThreadId,
        cx: &mut Context<Self>,
    ) {
        // The backend marks it as read too, this is only sooner.
        if let Loadable::Ready(threads) = &mut self.data.threads
            && let Some(listed) = threads.iter_mut().find(|it| it.id == thread)
        {
            listed.unread = false;
        }
        self.backend.watch_thread(Some(&thread));
        self.data.last_thread = Some(thread.to_string());
        self.data.selected_thread = Some(thread);
        self.data.is_thread_open = true;
        self.reload(Slot::Thread, cx);
    }

    /// Closes the panel of the thread and forgets what was in it.
    pub(crate) fn forget_thread(&mut self) {
        if self.data.selected_thread.take().is_some() {
            self.data.last_thread = None;
            self.backend.watch_thread(None);
        }
        self.data.is_thread_open = false;
        self.data.thread = Loadable::Loading;
        self.loads.remove(&Slot::Thread);
        self.chat_ticker = None;
    }

    /// Hides the panel. The thread stays selected, but nobody looks at it.
    pub(crate) fn hide_thread(&mut self) {
        self.data.is_thread_open = false;
        self.data.last_thread = None;
        self.backend.watch_thread(None);
        // A conversation that is not seen need not be read. The list still watches its state.
        self.chat_ticker = None;
    }

    /// Starts Claude for the thread, so that the first message need not wait for it. When it fails, the
    /// panel says why.
    pub fn start_thread(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        // Also each letter of a message asks for it.
        if self.starting.contains_key(&thread) {
            return;
        }
        self.note("start thread", &thread);
        let backend = self.backend.clone();
        let started = thread.clone();
        let task = cx.spawn(async move |this, cx| {
            let start = cx.background_spawn(async move {
                let params = started.to_string();
                let call = |backend: &dyn Backend| backend.start_thread(&started);
                // `observe` has written a failure down.
                let result =
                    observe(backend.as_ref(), "start_thread", &params, false, call);
                (started, result.is_ok())
            });
            let (started, is_ok) = start.await;
            tracing::debug!(thread = started.as_str(), is_ok, "the start has ended");
            update(&this, cx, |this, _| {
                this.starting.remove(&started);
            });
        });
        self.starting.insert(thread, task);
    }

    // Drafts

    /// Keeps the message that is being written, after a pause. The first letter starts Claude when it
    /// does not run.
    pub fn keep_draft(
        &mut self,
        thread: ThreadId,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let detail = self.data.thread.ready().filter(|it| it.thread.id == thread);
        let chat = detail.and_then(|it| it.chat.as_ref());
        let is_off = chat.is_some_and(|it| it.claude == ClaudeState::Off);
        if is_off && !text.trim().is_empty() {
            self.start_thread(thread.clone(), cx);
        }
        let waiting = thread.clone();
        let pause = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DRAFT_DELAY).await;
            update(&this, cx, |this, cx| this.save_draft(&waiting, cx).detach());
        });
        self.drafts.0.insert(thread, (text, pause));
    }

    /// The message was sent, so what was kept of it is no longer a draft.
    pub(crate) fn drop_draft(&mut self, thread: &ThreadId) {
        self.drafts.0.remove(thread);
    }

    fn save_draft(&mut self, thread: &ThreadId, cx: &mut Context<Self>) -> Task<()> {
        let Some((text, _)) = self.drafts.0.remove(thread) else {
            return Task::ready(());
        };
        let (backend, thread) = (self.backend.clone(), thread.clone());
        cx.background_spawn(async move {
            let params = thread.to_string();
            let call = |backend: &dyn Backend| backend.set_draft(&thread, &text);
            // `observe` writes a failure down. The text is still in the field.
            if observe(backend.as_ref(), "set_draft", &params, true, call).is_ok() {
                tracing::trace!(thread = thread.as_str(), "the draft is saved");
            }
        })
    }

    /// Saves at once all that waits for its pause, for the end of the application.
    pub fn save_waiting(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let waiting: Vec<_> = self.drafts.0.keys().cloned().collect();
        let mut saves: Vec<_> =
            waiting.iter().map(|it| self.save_draft(it, cx)).collect();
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
