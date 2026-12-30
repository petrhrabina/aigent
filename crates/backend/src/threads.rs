//! The threads: conversations of Claude Code, of which this has the state, the transcript and the
//! running Claude of those that are open. The text of a message is in no log.
//!
//! Every method may wait for Claude, but `watch` and `busy`, which the thread of the window calls.

mod choices;
mod request;
mod talk;

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, OnceLock, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use claude_agent::{
    About, Claude, Conversation, Error, Event, Events, Message, Options, Page,
    Priority, SystemPrompt,
};
use crossbeam_channel::Sender;
use domain::{
    BackendError, BackendEvent, ChatOption, ChatOptions, ClaudeState, Decision,
    ErrorKind, EventSender, Listing, Mode, Model, Profile, ProjectId, Result,
    Thread, ThreadDetail, ThreadId, ThreadStatus, WorkspaceId, begins_anew,
    checked_name,
};
use futures::executor::block_on_stream;
use futures::future::join_all;
use page::LocalPages;
use parking_lot::Mutex;
use process::Environment;
use proxy::worktrees;
use serde_json::json;
use store::{Store, ThreadMeta};
use uuid::Uuid;
use workspace::{LocalStore, Store as _};
use worktree::{Folder, Tenant};

use crate::claude::{Account, ClaudeSettings, Fault, within};
use crate::page_tools::{self, Reader};
use crate::transcript::TranscriptReader;
use choices::Choices;
use talk::{NEW_THREAD, NOT_SENT, STOPPED, State, Talk};

/// How long a list and a stored conversation may take, also a big one on a busy computer.
const READING: Duration = Duration::from_secs(60);

/// How long Claude Code may start. It starts the servers of the person's settings too.
const OPENING: Duration = Duration::from_secs(60);

/// How long the smaller calls may take.
const CALL: Duration = Duration::from_secs(20);

/// How long Claude may take to stop. Then it is closed, a stop has to work always.
const STOPPING: Duration = Duration::from_secs(5);

pub(crate) struct Threads {
    shared: Arc<Shared>,
}

struct Shared {
    account: Account,
    store: Store,
    worktrees: worktree::LocalStore,
    events: EventSender,
    /// Set when there are pages.
    pages: Arc<OnceLock<Arc<LocalPages>>>,
    /// All that the window was told about.
    talks: Mutex<HashMap<ThreadId, Arc<Talk>>>,
    /// The one in sight.
    watched: Mutex<Option<ThreadId>>,
    choices: Mutex<Choices>,
    /// Wakes the keeper.
    keeper: Sender<()>,
    /// For the threads that must not keep it alive.
    this: Weak<Shared>,
}

/// The threads stay when their folder goes away, every Claude in it ends, whatever it does.
impl Tenant for Shared {
    fn objection(&self, _: &Path) -> Option<String> {
        None
    }

    fn leave(&self, folder: &Path) -> bool {
        let mut talks: Vec<_> = self.talks.lock().values().cloned().collect();
        talks.retain(|it| it.state.lock().thread.cwd.starts_with(folder));
        for talk in &talks {
            // One that is just starting is waited for, it could not be closed.
            let _opening = talk.opening.lock();
            let is_there = {
                let state = talk.state.lock();
                state.session.is_some() || state.has_work()
            };
            if !is_there {
                continue;
            }
            let (returned, session) =
                self.change(talk, |state| (state.close(None), state.put_away()));
            drop(session);
            self.give_back(talk, returned);
        }
        !talks.is_empty()
    }
}

impl Threads {
    /// Starts nothing of Claude yet.
    pub fn new(
        settings: ClaudeSettings,
        environment: Environment,
        chosen: Option<Arc<dyn settings::Files>>,
        store: Store,
        worktrees: worktree::LocalStore,
        events: EventSender,
        pages: Arc<OnceLock<Arc<LocalPages>>>,
    ) -> Result<Self> {
        let (keeper, woken) = crossbeam_channel::unbounded();
        let shared = Arc::new_cyclic(|this| Shared {
            account: Account::new(settings, environment, chosen),
            choices: Mutex::new(Choices::load(&store)),
            store,
            worktrees,
            events,
            pages,
            talks: Mutex::default(),
            watched: Mutex::default(),
            keeper,
            this: this.clone(),
        });
        let tidied = Arc::downgrade(&shared);
        let tenant: Weak<Shared> = tidied.clone();
        shared.worktrees.let_to(tenant);
        // Without the threads there is nothing to come back to, and the next wait is the end.
        let tidy = move || tidied.upgrade()?.tidy();
        keeper::start("idle threads of Claude", woken, tidy).map_err(|error| {
            BackendError::failed("The threads cannot be used", error)
        })?;
        Ok(Self { shared })
    }

    pub fn profile(&self) -> Profile {
        self.shared.account.profile()
    }

    /// Gives the same Claude to who is no thread.
    pub fn claude(&self) -> impl Fn() -> Result<Claude> + Send + Sync + use<> {
        let shared = self.shared.clone();
        move || {
            let claude = shared.account.claude();
            claude.map_err(|it| it.told("Claude cannot be asked"))
        }
    }

    /// The threads of the workspace over the folder `cwd`, also those of the other worktrees of its
    /// repository, and of those that are gone, the last used first.
    pub fn list(
        &self,
        workspace: &WorkspaceId,
        cwd: &Path,
    ) -> Result<Listing<Thread>> {
        let known = self.shared.worktrees.folders(cwd)?;
        // Claude Code itself looks only to the worktrees that git has now.
        let now = worktrees::list(cwd).unwrap_or_else(|error| {
            tracing::debug!("the worktrees are not known: {}", error.message);
            Vec::new()
        });
        let is_now =
            |cwd: &Path| now.iter().any(|it| !it.is_missing && it.path == cwd);
        let gone = known.iter().filter(|it| !is_now(&it.cwd));
        let mut folders = vec![cwd.to_path_buf()];
        folders.extend(gone.map(|it| it.cwd.clone()));
        let stored = self.shared.account.call(READING, move |claude| {
            let lists = folders.iter().map(|folder| {
                let conversations = claude.conversations(folder.clone());
                async move { conversations.list(Page::default()).await }
            });
            let lists = join_all(lists);
            async move {
                let lists = lists.await.into_iter();
                let lists = lists.collect::<claude_agent::Result<Vec<_>>>()?;
                Ok(lists.into_iter().flatten().collect::<Vec<_>>())
            }
        });
        let stored = stored.map_err(|it| it.told("The threads cannot be loaded"))?;
        let metas = self.shared.store.thread_metas()?;
        self.shared
            .take_over(workspace, cwd, &stored, metas, &known);
        self.shared.keep_folders(workspace, cwd, &known);
        let talks = self.shared.talks_of(workspace);
        let mut threads: Vec<_> = talks
            .iter()
            .map(|it| it.state.lock().thread.clone())
            .collect();
        threads.sort_by_key(|it| Reverse(it.modified));
        Ok(threads.into())
    }

    /// The conversation, read from the disk when nobody has opened it yet. Claude does not start.
    pub fn detail(&self, id: &ThreadId) -> Result<ThreadDetail> {
        let talk = self.shared.talk(id)?;
        self.shared.read(&talk)?;
        let models = self.shared.choices.lock().models.clone();
        Ok(talk.state.lock().detail(models))
    }

    /// A new thread in the folder. One that nobody has written anything to is given again, so that they
    /// do not pile up.
    pub fn create(&self, workspace: &WorkspaceId, cwd: &Path) -> Thread {
        for talk in self.shared.talks_of(workspace) {
            let state = talk.state.lock();
            let is_free = state.is_blank() && !state.is_placed;
            if is_free && !state.thread.archived && state.thread.cwd == cwd {
                return state.thread.clone();
            }
        }
        let now = SystemTime::now();
        // Claude Code takes the id over, so the thread keeps it for ever.
        let id = ThreadId::new(Uuid::new_v4().to_string());
        let thread = Thread {
            title: NEW_THREAD.to_string(),
            created: now,
            modified: now,
            ..Shared::blank(id, cwd)
        };
        let talk = self.shared.add(workspace, thread.clone(), true);
        talk.state.lock().options = self.shared.choices.lock().for_new();
        thread
    }

    pub fn rename(&self, id: &ThreadId, title: &str) -> Result<()> {
        let title = checked_name(title, "A thread")?.to_string();
        let talk = self.shared.talk(id)?;
        if !talk.state.lock().is_new {
            self.shared.store_title(id, &title)?;
        }
        self.shared.change(&talk, |state| {
            state.title_to_give = state.is_new.then(|| title.clone());
            state.thread.title = title;
        });
        Ok(())
    }

    /// Hides the thread, or takes it back. Its Claude is closed.
    pub(crate) fn set_archived(
        &self,
        id: &ThreadId,
        is_archived: bool,
    ) -> Result<()> {
        let talk = self.shared.talk(id)?;
        let (is_new, is_blank, is_busy) = {
            let state = talk.state.lock();
            (state.is_new, state.is_blank(), state.is_busy())
        };
        if is_archived && is_busy {
            return Err(BackendError::refused(
                "Claude works in the thread, stop it first",
            ));
        }
        if !is_new {
            let conversation = id.to_string();
            let done = self.shared.account.call(CALL, move |claude| {
                let (conversations, id) =
                    (claude.conversations(None), conversation.clone());
                async move {
                    if is_archived {
                        conversations.archive(&id).await
                    } else {
                        conversations.unarchive(&id).await
                    }
                }
            });
            done.map_err(|it| {
                self.shared.gone_or(id, it, "The archive was not changed")
            })?;
        }
        let session = self.shared.change(&talk, |state| {
            state.thread.archived = is_archived;
            is_archived.then(|| state.put_away()).flatten()
        });
        drop(session);
        // There is nothing in it to be found by again.
        if is_blank && is_archived {
            self.shared.talks.lock().remove(id);
        }
        Ok(())
    }

    pub(crate) fn workspace_of(&self, id: &ThreadId) -> Result<WorkspaceId> {
        Ok(self.shared.talk(id)?.state.lock().workspace.clone())
    }

    /// Puts the thread in a project, or in none.
    pub(crate) fn assign(
        &self,
        id: &ThreadId,
        project: Option<&ProjectId>,
    ) -> Result<()> {
        let talk = self.shared.talk(id)?;
        {
            // The user is to know when it is not kept.
            let _saving = talk.saving.lock();
            let meta = ThreadMeta {
                project: project.cloned(),
                is_placed: true,
                ..talk.state.lock().meta()
            };
            self.shared.store.set_thread_meta(&meta)?;
        }
        self.shared.change(&talk, |state| {
            state.is_placed = true;
            state.thread.project = project.cloned();
        });
        Ok(())
    }

    pub fn watch(&self, id: Option<&ThreadId>) {
        *self.shared.watched.lock() = id.cloned();
        self.shared.wake_keeper();
    }

    pub fn start(&self, id: &ThreadId) -> Result<()> {
        let talk = self.shared.talk(id)?;
        self.shared.open(&talk)
    }

    pub fn set_draft(&self, id: &ThreadId, text: &str) -> Result<()> {
        let talk = self.shared.talk(id)?;
        self.shared.change(&talk, |state| {
            state.is_unsaved |= state.draft != text;
            state.draft = text.to_string();
        });
        Ok(())
    }

    pub fn busy(&self) -> Vec<(WorkspaceId, Thread)> {
        let talks: Vec<_> = self.shared.talks.lock().values().cloned().collect();
        let busy = talks.iter().filter_map(|talk| {
            let state = talk.state.lock();
            state
                .has_work()
                .then(|| (state.workspace.clone(), state.thread.clone()))
        });
        busy.collect()
    }

    pub fn send(&self, id: &ThreadId, text: &str) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Err(BackendError::refused("The message is empty"));
        }
        // It would leave this thread with another conversation than the one it is known by.
        if begins_anew(text) {
            return Err(BackendError::refused(
                "A thread is one conversation, start a new thread instead",
            ));
        }
        let talk = self.shared.talk(id)?;
        let has_begun = self.shared.change(&talk, |state| {
            // It was kept while it was being written.
            if state.draft.trim() == text {
                state.draft.clear();
            }
            if state.is_in_turn() {
                state.enqueue(text.to_string());
                if state.held.take().is_some() {
                    // What was stopped is only ending. The new message is the one that goes on.
                    state.queue.rotate_right(1);
                }
                return false;
            }
            state.begin(text.to_string(), false);
            true
        });
        if has_begun {
            self.shared.deliver_or_return(&talk, text, None)
        } else {
            Ok(())
        }
    }

    pub fn take_queued(&self, id: &ThreadId, message: u64) -> Result<String> {
        let talk = self.shared.talk(id)?;
        let taken = self
            .shared
            .change(&talk, |state| state.take_queued(message));
        taken.ok_or_else(already_sent)
    }

    pub fn raise_queued(&self, id: &ThreadId, message: u64) -> Result<()> {
        let talk = self.shared.talk(id)?;
        self.shared.change(&talk, |state| {
            let place = state.place_in_queue(message);
            let place = place.ok_or_else(already_sent)?;
            if place > 0 {
                state.queue.swap(place, place - 1);
                state.is_unsaved = true;
            }
            Ok(())
        })
    }

    /// Sends a message of the queue now. The answer that is being written ends by it, Claude Code does
    /// that by itself.
    pub fn send_queued(&self, id: &ThreadId, message: u64) -> Result<()> {
        let talk = self.shared.talk(id)?;
        let (text, priority) = self.shared.change(&talk, |state| {
            if state.sending.is_some() {
                return Err(BackendError::refused(
                    "Another message is just being sent, try it again in a moment",
                ));
            }
            let priority = state.is_in_turn().then_some(Priority::Now);
            let text = state.take_queued(message).ok_or_else(already_sent)?;
            state.begin(text.clone(), true);
            Ok((text, priority))
        })?;
        self.shared.deliver_or_return(&talk, &text, priority)
    }

    /// Changes how Claude works in the thread. One that runs is told first, and when it refuses, nothing
    /// has changed.
    pub fn set_option(&self, id: &ThreadId, option: &ChatOption) -> Result<()> {
        let talk = self.shared.talk(id)?;
        // One that is just starting was told of the options before.
        let _opening = talk.opening.lock();
        let models = self.shared.choices.lock().models.clone();
        let (session, before) = {
            let state = talk.state.lock();
            (state.session.clone(), state.options.clone())
        };
        let options = changed(before.clone(), option, &models)?;
        if let Some(session) = session {
            let (told, wanted) = (options.clone(), option.clone());
            let has_effort = before.effort == options.effort;
            let done = within(CALL, async move {
                match wanted {
                    ChatOption::Mode(mode) => {
                        return session
                            .set_permission_mode(choices::sdk_mode(mode))
                            .await;
                    }
                    ChatOption::Model(_) => {
                        session.set_model(told.model.as_deref()).await?;
                        if has_effort {
                            return Ok(());
                        }
                    }
                    ChatOption::Effort(_) => {}
                }
                // Without a level it goes back to that of the model.
                let settings = json!({ "effortLevel": told.effort });
                session.apply_settings(settings).await
            });
            match done {
                Ok(()) => {}
                // The next one is told when it starts.
                Err(fault) if fault.is_end() => {}
                Err(fault) => return Err(not_changed(option_name(option), fault)),
            }
        }
        let is_mode = matches!(option, ChatOption::Mode(_));
        self.shared
            .change(&talk, |state| state.choose(options.clone(), is_mode));
        if !is_mode {
            self.shared.know(|known| {
                (known.model, known.effort) = (options.model, options.effort);
            });
        }
        Ok(())
    }

    pub fn stop(&self, id: &ThreadId) -> Result<()> {
        let talk = self.shared.talk(id)?;
        let session = self.shared.change(&talk, |state| {
            if !state.is_busy() {
                return Err(BackendError::refused(
                    "The thread has already finished",
                ));
            }
            state.is_cancelled = state.sending.is_some();
            state.hold(STOPPED);
            Ok(state.session.clone().filter(|_| state.sending.is_none()))
        })?;
        let Some(session) = session else {
            return Ok(());
        };
        let stopped = within(STOPPING, async move { session.interrupt().await });
        if let Err(error) = stopped {
            tracing::warn!(
                thread = id.as_str(),
                error = &error as &dyn std::error::Error,
                "Claude did not stop, so it is closed"
            );
            let (returned, session) = self
                .shared
                .change(&talk, |state| (state.close(None), state.put_away()));
            drop(session);
            self.shared.give_back(&talk, returned);
        }
        Ok(())
    }

    pub fn answer(
        &self,
        id: &ThreadId,
        request: &str,
        decision: &Decision,
    ) -> Result<()> {
        let talk = self.shared.talk(id)?;
        self.shared.change(&talk, |state| {
            state
                .answer(request, decision)
                .map_err(BackendError::refused)
        })
    }

    /// Ends every Claude of a workspace that was removed. The conversations stay on the disk, and what
    /// was being written stays in the store for when the folder comes back.
    pub fn forget(&self, workspace: &WorkspaceId) {
        for talk in self.shared.talks_of(workspace) {
            self.shared.talks.lock().remove(&talk.id);
            let session = talk.state.lock().put_away();
            drop(session);
        }
    }
}

impl Shared {
    /// Marks the thread in sight as read and closes the Claude of a thread that nobody looks at and that
    /// has done nothing for long enough: each is a process of hundreds of megabytes. Returns when to look
    /// again.
    fn tidy(&self) -> Option<Instant> {
        let watched = self.watched.lock().clone();
        let talks: Vec<_> = self.talks.lock().values().cloned().collect();
        let (now, mut next) = (Instant::now(), None);
        for talk in talks {
            let mut state = talk.state.lock();
            if watched.as_ref() == Some(&talk.id) {
                state.quiet_since = None;
                let is_unread = state.thread.unread;
                drop(state);
                if is_unread {
                    self.change(&talk, |state| {
                        state.thread.unread = false;
                        state.is_unsaved = true;
                    });
                }
                continue;
            }
            if !state.is_idle() {
                state.quiet_since = None;
                continue;
            }
            let since = *state.quiet_since.get_or_insert(now);
            // It was only looked at, so there is nothing to come back to.
            let is_unused = state.session.is_some() && !state.is_used;
            let end = since + self.account.settings.idle;
            drop(state);
            if is_unused || end <= now {
                let session = self.change(&talk, |state| {
                    state.is_idle().then(|| state.put_away()).flatten()
                });
                if session.is_some() {
                    tracing::debug!(
                        thread = talk.id.as_str(),
                        "an idle Claude is closed"
                    );
                }
            } else {
                next = Some(next.map_or(end, |next: Instant| next.min(end)));
            }
        }
        next
    }

    fn wake_keeper(&self) {
        if self.keeper.send(()).is_err() {
            tracing::error!("the thread that closes idle conversations has ended");
        }
    }

    fn talk(&self, id: &ThreadId) -> Result<Arc<Talk>> {
        let known = self.talks.lock().get(id).cloned();
        known.ok_or_else(|| BackendError::not_found(format!("The thread {id}")))
    }

    fn talks_of(&self, workspace: &WorkspaceId) -> Vec<Arc<Talk>> {
        let mut talks: Vec<_> = self.talks.lock().values().cloned().collect();
        talks.retain(|it| it.state.lock().workspace == *workspace);
        talks
    }

    fn add(
        &self,
        workspace: &WorkspaceId,
        thread: Thread,
        is_new: bool,
    ) -> Arc<Talk> {
        let talk = Arc::new(Talk::new(workspace.clone(), thread, is_new));
        self.talks.lock().insert(talk.id.clone(), talk.clone());
        talk
    }

    fn blank(id: ThreadId, cwd: &Path) -> Thread {
        Thread {
            id,
            profile: domain::ProfileId::new(crate::claude::PROFILE),
            title: String::new(),
            cwd: cwd.to_path_buf(),
            project: None,
            status: ThreadStatus::Idle,
            created: SystemTime::UNIX_EPOCH,
            modified: SystemTime::UNIX_EPOCH,
            archived: false,
            unread: false,
        }
    }

    /// Changes the state of a thread and tells what has changed by it. The only way to change one that
    /// the window knows.
    fn change<T>(&self, talk: &Talk, change: impl FnOnce(&mut State) -> T) -> T {
        let is_watched = self.watched.lock().as_ref() == Some(&talk.id);
        let mut state = talk.state.lock();
        let before = state.thread.clone();
        let had_work = state.has_work();
        let result = change(&mut state);

        state.thread.status = state.status();
        let is_over = |it| matches!(it, ThreadStatus::Idle | ThreadStatus::Failed);
        if !is_over(before.status) && is_over(state.thread.status) && !is_watched {
            state.thread.unread = true;
            state.is_unsaved = true;
        }
        // Sent under the lock, so that they come in the order of the changes.
        self.events.send(&BackendEvent::ThreadChanged {
            thread: talk.id.clone(),
        });
        if state.thread != before {
            self.events.send(&BackendEvent::ThreadListed {
                workspace: state.workspace.clone(),
                thread: state.thread.clone(),
                was: before.status,
            });
        }
        let is_unsaved = std::mem::take(&mut state.is_unsaved);
        let may_rest = had_work && !state.has_work();
        drop(state);

        if is_unsaved {
            self.save(talk);
        }
        if may_rest {
            self.wake_keeper();
        }
        result
    }

    fn save(&self, talk: &Talk) {
        let _saving = talk.saving.lock();
        let meta = talk.state.lock().meta();
        if let Err(error) = self.store.set_thread_meta(&meta) {
            tracing::error!(
                thread = talk.id.as_str(),
                error = &error as &dyn std::error::Error,
                "the draft and the state of a thread are not saved"
            );
        }
    }

    /// Puts what is on the disk together with what is known of the threads that are open.
    fn take_over(
        &self,
        workspace: &WorkspaceId,
        cwd: &Path,
        stored: &[Conversation],
        metas: Vec<ThreadMeta>,
        folders: &[Folder],
    ) {
        let mut metas: HashMap<_, _> = metas
            .into_iter()
            .map(|it| (it.thread.clone(), it))
            .collect();
        let mut found = HashSet::new();
        for conversation in stored {
            let id = ThreadId::new(&conversation.session_id);
            found.insert(id.clone());
            let known = self.talks.lock().get(&id).cloned();
            let talk = known.unwrap_or_else(|| {
                let cwd = conversation.cwd.as_deref().unwrap_or(cwd);
                let mut thread = Self::blank(id.clone(), cwd);
                thread.title = NEW_THREAD.to_string();
                let meta = metas.remove(&id);
                thread.unread = meta.as_ref().is_some_and(|it| it.unread);
                let talk = self.add(workspace, thread, false);
                if let Some(meta) = meta {
                    restore(&mut talk.state.lock(), meta);
                }
                talk
            });
            let mut state = talk.state.lock();
            // What Claude does now is known sooner here than on the disk.
            if !state.is_busy() {
                state.learn(conversation);
            }
        }

        // What was written to a thread that has no conversation, never had one or lost it.
        metas.retain(|id, it| {
            let is_here = it.cwd == cwd
                || it.workspace.as_ref() == Some(workspace)
                || folders.iter().any(|folder| folder.cwd == it.cwd);
            is_here && !found.contains(id) && !self.talks.lock().contains_key(id)
        });
        for (id, meta) in metas {
            if meta.draft.is_empty() && meta.queue.is_empty() {
                if let Err(error) = self.store.remove_thread_meta(&id) {
                    tracing::warn!(
                        error = &error as &dyn std::error::Error,
                        "the record of a deleted thread stays"
                    );
                }
                continue;
            }
            let time = meta.created.unwrap_or_else(SystemTime::now);
            let mut thread = Self::blank(id, &meta.cwd);
            thread.title = NEW_THREAD.to_string();
            (thread.created, thread.modified) = (time, time);
            let talk = self.add(workspace, thread, true);
            restore(&mut talk.state.lock(), meta);
        }

        // A thread that the user has put nowhere is in the project of its folder, also of one that is
        // gone.
        for talk in self.talks_of(workspace) {
            let mut state = talk.state.lock();
            if !state.is_placed {
                let of = folders.iter().find(|it| it.cwd == state.thread.cwd);
                state.thread.project = of.and_then(|it| it.project.clone());
            }
        }

        // Those that somebody has deleted meanwhile, such as Claude Code after a month.
        self.talks.lock().retain(|id, talk| {
            let state = talk.state.lock();
            state.workspace != *workspace
                || state.is_new
                || state.session.is_some()
                || state.is_busy()
                || found.contains(id)
        });
    }

    /// Remembers the worktrees that have a thread. After one is gone, nothing else leads to its threads.
    fn keep_folders(&self, workspace: &WorkspaceId, main: &Path, known: &[Folder]) {
        let talks = self.talks_of(workspace);
        let mut folders: HashSet<_> = talks
            .iter()
            .map(|it| it.state.lock().thread.cwd.clone())
            .collect();
        folders.remove(main);
        for row in known {
            folders.remove(&row.cwd);
        }
        for cwd in folders {
            if let Err(error) = self.worktrees.keep(&cwd, main) {
                tracing::warn!(
                    error = &error as &dyn std::error::Error,
                    "the threads of a worktree will not be found without it"
                );
            }
        }
    }

    /// Reads the stored conversation, when it was not read yet.
    fn read(&self, talk: &Talk) -> Result<()> {
        let _reading = talk.reading.lock();
        {
            let mut state = talk.state.lock();
            if state.reader.is_some() {
                return Ok(());
            }
            if state.is_new {
                state.reader = Some(TranscriptReader::default());
                return Ok(());
            }
        }
        let id = talk.id.to_string();
        let read = self.account.call(READING, move |claude| {
            let (conversations, id) = (claude.conversations(None), id.clone());
            async move {
                let messages = conversations.messages(&id, Page::default()).await?;
                let agents = conversations.all_subagent_messages(&id).await?;
                Ok((messages, agents))
            }
        });
        let (messages, agents) = read.map_err(|it| {
            self.gone_or(&talk.id, it, "The conversation cannot be read")
        })?;
        let reader = transcript(&messages, agents);
        {
            let mut state = talk.state.lock();
            state.reader = Some(reader);
            // Claude knows it better, as long as it has said something here.
            if state.context.is_none() {
                for message in &messages {
                    state.learn_use(message);
                }
            }
        }
        // Nobody may be looking at it any more.
        self.wake_keeper();
        Ok(())
    }

    /// Starts Claude for the thread, when it does not run.
    fn open(&self, talk: &Arc<Talk>) -> Result<()> {
        let _opening = talk.opening.lock();
        if talk.state.lock().session.is_some() {
            return Ok(());
        }
        self.change(talk, |state| state.claude = ClaudeState::Starting);
        // First the history: once Claude runs, it writes to the same file.
        let opened = self.read(talk).and_then(|()| self.open_session(talk));
        if let Err(error) = &opened {
            self.change(talk, |state| {
                state.claude = ClaudeState::Failed(error.clone());
            });
        }
        opened
    }

    fn open_session(&self, talk: &Arc<Talk>) -> Result<()> {
        let (cwd, is_new, chosen) = {
            let state = talk.state.lock();
            let cwd = state.thread.cwd.clone();
            (cwd, state.is_new, state.options.clone())
        };
        if !cwd.is_dir() {
            return Err(BackendError::refused(format!(
                "The folder {} is not on the disk, Claude has nowhere to work",
                cwd.display()
            )));
        }
        // A new one that has ended soon need not be on the disk, though it was started already.
        let stored = self.stored(&talk.id);
        let stored = stored.map_err(|it| it.told("Claude cannot start"))?;
        if stored.is_none() && !is_new {
            return Err(gone());
        }
        let id = talk.id.to_string();
        let mut options = Options {
            cwd: Some(cwd),
            system_prompt: Some(SystemPrompt::ClaudeCode { append: None }),
            include_partial_messages: true,
            asks_permission: true,
            // They are declined, but the user gets to know of it.
            asks_input: true,
            // Not that of the settings, which can let Claude change files without a word.
            permission_mode: Some(choices::sdk_mode(chosen.mode)),
            model: chosen.model.clone(),
            ..Options::default()
        };
        if let Some(effort) = &chosen.effort {
            options.other.insert("effort".into(), json!(effort));
        }
        options
            .other
            .insert("forwardSubagentText".into(), json!(true));
        match stored {
            Some(_) => options.resume = Some(id),
            None => {
                options.other.insert("sessionId".into(), json!(id));
            }
        }
        if let Some(pages) = self.pages.get() {
            let (shared, talk) = (self.this.clone(), Arc::downgrade(talk));
            let reader = move || match (shared.upgrade(), talk.upgrade()) {
                (Some(shared), Some(talk)) => shared.reader(&talk),
                _ => Err(gone()),
            };
            options.tools = page_tools::tools(pages, reader);
            options.allowed_tools = page_tools::names();
        }
        let opened = self.account.call(OPENING, move |claude| {
            let options = options.clone();
            async move { claude.open(options).await }
        });
        let (session, events, about) =
            opened.map_err(|it| it.told("Claude cannot start"))?;
        let session = Arc::new(session);
        let gone = self.learn_models(&about, chosen.model.as_deref());
        if gone.is_some() {
            let session = session.clone();
            within(CALL, async move { session.set_model(None).await })
                .map_err(|it| it.told("Claude cannot start"))?;
        }
        let mode = about.other.get("current_permission_mode");
        let mode = mode.and_then(serde_json::Value::as_str);
        let mode = mode.and_then(choices::mode_named);
        let number = self.change(talk, |state| {
            state.session = Some(session);
            state.session_number += 1;
            state.is_used = false;
            state.claude = ClaudeState::Ready;
            if let Some(name) = gone {
                state.options.model = None;
                state.is_unsaved = true;
                state.note = Some(format!(
                    "The model {name} is no longer offered, Claude uses the default one"
                ));
            }
            // The settings of the organization can forbid a mode.
            if let Some(mode) = mode.filter(|it| *it != chosen.mode) {
                state.note = Some(format!(
                    "Claude did not take the mode {}, it works in {}",
                    chosen.mode.name(),
                    mode.name()
                ));
            }
            state.mode_is(mode.unwrap_or(chosen.mode));
            state.session_number
        });
        // Each one has a thread that waits for what its Claude says, and ends with it.
        let (shared, talk) = (self.this.clone(), Arc::downgrade(talk));
        let listening = thread::Builder::new()
            .name("a thread of Claude".into())
            .spawn(move || listen(&shared, &talk, number, events));
        listening.map_err(|error| {
            BackendError::failed("Claude cannot be listened to", error)
        })?;
        // The user can be elsewhere already.
        self.wake_keeper();
        Ok(())
    }

    /// Whose pages the thread reads now: in a worktree those of its project, whatever the user has said of
    /// the thread.
    fn reader(&self, talk: &Talk) -> Result<Reader> {
        let (workspace, cwd, placed) = {
            let state = talk.state.lock();
            let placed = state.is_placed.then(|| state.thread.project.clone());
            (state.workspace.clone(), state.thread.cwd.clone(), placed)
        };
        let mut rows = LocalStore::new(self.store.database().clone())
            .list()?
            .into_iter();
        let main = rows.find(|row| row.id == workspace).ok_or_else(|| {
            BackendError::not_found(format!("The workspace {workspace}"))
        })?;
        let folders = self.worktrees.folders(&main.cwd)?;
        let of_folder = folders.into_iter().find(|row| row.cwd == cwd);
        let of_folder = of_folder.and_then(|row| row.project);
        let project = match placed {
            // Only a worktree that is still there goes before the word of the user.
            Some(placed) => {
                let now = worktrees::list(&main.cwd).map_err(|error| {
                    let cause = std::io::Error::other(error.message);
                    BackendError::failed("The worktrees are not known", cause)
                })?;
                if now.iter().any(|it| it.path == cwd) {
                    of_folder
                } else {
                    placed
                }
            }
            None => of_folder,
        };
        Ok(Reader { workspace, project })
    }

    /// Keeps what Claude Code has said it offers. Returns the name of the chosen model when it is not there
    /// any more.
    fn learn_models(&self, about: &About, chosen: Option<&str>) -> Option<String> {
        let known = self.choices.lock().models.clone();
        let (models, is_there) = choices::models_of(about, &known, chosen);
        let chosen = chosen.filter(|_| !is_there);
        let is_new = !models.is_empty() && *known != models;
        if is_new || chosen.is_some() {
            self.know(|known| {
                if is_new {
                    known.models = Arc::new(models);
                }
                if known.model.as_deref() == chosen {
                    known.model = None;
                }
            });
        }
        let chosen = chosen?;
        let old = known.iter().find(|it| it.value == chosen);
        Some(old.map_or_else(|| chosen.to_string(), |it| it.name.clone()))
    }

    /// Changes what is known of the choices, also for the next start.
    fn know(&self, change: impl FnOnce(&mut Choices)) {
        let mut choices = self.choices.lock();
        change(&mut choices);
        // Under the lock, so that the last write is the last state.
        if let Err(error) = choices.save(&self.store) {
            tracing::error!(
                error = &error as &dyn std::error::Error,
                "the choices for the next threads are not saved"
            );
        }
    }

    fn deliver_or_return(
        &self,
        talk: &Arc<Talk>,
        text: &str,
        priority: Option<Priority>,
    ) -> Result<()> {
        let sent = self.deliver(talk, text, priority);
        if sent.is_err() {
            self.change(talk, |state| {
                let why = if state.is_cancelled {
                    STOPPED
                } else {
                    NOT_SENT
                };
                state.not_sent(why);
            });
        }
        sent
    }

    fn deliver(
        &self,
        talk: &Arc<Talk>,
        text: &str,
        priority: Option<Priority>,
    ) -> Result<()> {
        let mut is_repeated = false;
        loop {
            self.open(talk)?;
            let _order = talk.order.lock();
            let (session, is_cancelled) = {
                let state = talk.state.lock();
                (state.session.clone(), state.is_cancelled)
            };
            if is_cancelled {
                return Err(BackendError::refused(
                    "It was stopped before it was sent",
                ));
            }
            let sent = match session {
                Some(session) => {
                    let text = text.to_string();
                    within(CALL, async move {
                        match priority {
                            Some(priority) => {
                                session.send_with(text, priority).await
                            }
                            None => session.send(text).await,
                        }
                    })
                }
                None => Err(Error::Ended.into()),
            };
            let error = match sent {
                Ok(id) => {
                    let text = text.to_string();
                    self.change(talk, |state| state.sent(id, text));
                    return Ok(());
                }
                Err(error) => error,
            };
            // It has ended since the last message. Late, it could still take the message, so it is
            // closed as well.
            let session = self.change(talk, State::put_away);
            drop(session);
            if is_repeated || matches!(error, Fault::Late(_)) {
                return Err(error.told("The message was not sent"));
            }
            is_repeated = true;
        }
    }

    /// Hands over what Claude has said in the session with this number.
    fn hear(&self, talk: &Arc<Talk>, number: u64, event: Event) {
        let is_end = matches!(event, Event::Message(Message::Result(_)));
        if let Event::Closed(Some(error)) = &event {
            tracing::warn!(thread = talk.id.as_str(), error, "Claude has ended");
        }
        let next = {
            let _order = talk.order.lock();
            let (returned, next) = self.change(talk, |state| {
                if state.session_number != number {
                    return (None, None);
                }
                let returned = state.hear(event);
                // In the same change, so that nobody is told that the thread is done.
                (returned, is_end.then(|| state.begin_next()).flatten())
            });
            self.give_back(talk, returned);
            next
        };
        if let Some(text) = next
            && let Err(error) = self.deliver_or_return(talk, &text, None)
        {
            // It is in the queue again, which says why it waits.
            tracing::warn!(
                thread = talk.id.as_str(),
                error = &error as &dyn std::error::Error,
                "a message of the queue was not sent"
            );
        }
        if is_end {
            self.learn_context(talk);
            self.refresh(talk);
        }
    }

    /// Asks Claude how full its context is and what takes it.
    fn learn_context(&self, talk: &Talk) {
        let Some(session) = talk.state.lock().session.clone() else {
            return;
        };
        match within(CALL, async move { session.context_usage().await }) {
            Ok(usage) => self.change(talk, |state| {
                state.context = Some(talk::context_use(&usage));
            }),
            // Its end is told by another event.
            Err(fault) if fault.is_end() => {}
            Err(fault) => tracing::warn!(
                thread = talk.id.as_str(),
                error = &fault as &dyn std::error::Error,
                "Claude does not say how full its context is"
            ),
        }
    }

    /// The text of a message that Claude has not taken goes back to the user.
    fn give_back(&self, talk: &Talk, text: Option<String>) {
        if let Some(text) = text {
            let thread = talk.id.clone();
            self.events
                .send(&BackendEvent::MessageReturned { thread, text });
        }
    }

    /// Claude Code names a conversation by itself, and only it knows how.
    fn refresh(&self, talk: &Talk) {
        let stored = match self.stored(&talk.id) {
            Ok(Some(stored)) => stored,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(
                    thread = talk.id.as_str(),
                    error = &error as &dyn std::error::Error,
                    "the name of the thread is not known"
                );
                return;
            }
        };
        let title = talk.state.lock().title_to_give.take();
        if let Some(title) = &title
            && let Err(error) = self.store_title(&talk.id, title)
        {
            tracing::error!(
                thread = talk.id.as_str(),
                error = &error as &dyn std::error::Error,
                "the thread did not get its name"
            );
        }
        self.change(talk, |state| {
            // The time of the file is that of the last message, which is known here already.
            let modified = state.thread.modified;
            state.is_unsaved |= state.is_new;
            state.learn(&stored);
            state.thread.modified = modified;
            if let Some(title) = title {
                state.thread.title = title;
            }
        });
    }

    fn stored(
        &self,
        id: &ThreadId,
    ) -> std::result::Result<Option<Conversation>, Fault> {
        let id = id.to_string();
        self.account.call(CALL, move |claude| {
            let (conversations, id) = (claude.conversations(None), id.clone());
            async move { conversations.get(&id).await }
        })
    }

    fn store_title(&self, id: &ThreadId, title: &str) -> Result<()> {
        let (conversation, title) = (id.to_string(), title.to_string());
        let done = self.account.call(CALL, move |claude| {
            let conversations = claude.conversations(None);
            let (id, title) = (conversation.clone(), title.clone());
            async move { conversations.rename(&id, &title).await }
        });
        done.map_err(|it| self.gone_or(id, it, "The thread was not renamed"))
    }

    /// The error of a call over a stored conversation. Most often it fails because somebody has deleted
    /// it, which the SDK says in many ways.
    fn gone_or(&self, id: &ThreadId, fault: Fault, what: &str) -> BackendError {
        let is_refused = matches!(fault, Fault::Claude(Error::Refused(_)));
        if is_refused && matches!(self.stored(id), Ok(None)) {
            return gone();
        }
        fault.told(what)
    }
}

/// The options after the change. What the new model does not know goes back to its own.
fn changed(
    mut options: ChatOptions,
    option: &ChatOption,
    models: &[Model],
) -> Result<ChatOptions> {
    match option {
        ChatOption::Mode(mode) => {
            if !Mode::OFFERED.contains(mode) {
                return Err(BackendError::refused(format!(
                    "The mode {} cannot be chosen here",
                    mode.name()
                )));
            }
            options.mode = *mode;
        }
        ChatOption::Model(model) => {
            options.model = model.clone().filter(|it| it != Model::DEFAULT);
            let value = options.model.as_deref().unwrap_or(Model::DEFAULT);
            let model = models.iter().find(|it| it.value == value);
            options.effort = options
                .effort
                .filter(|effort| model.is_none_or(|it| it.efforts.contains(effort)));
        }
        ChatOption::Effort(effort) => options.effort.clone_from(effort),
    }
    Ok(options)
}

fn option_name(option: &ChatOption) -> &'static str {
    match option {
        ChatOption::Mode(_) => "mode",
        ChatOption::Model(_) => "model",
        ChatOption::Effort(_) => "effort",
    }
}

/// Claude can say no with a reason, which is no fault.
fn not_changed(what: &str, fault: Fault) -> BackendError {
    match fault {
        Fault::Claude(Error::Refused(reason)) => BackendError::refused(format!(
            "Claude did not take the {what}: {reason}"
        )),
        fault => fault.told(&format!("The {what} was not changed")),
    }
}

fn already_sent() -> BackendError {
    BackendError::refused("The message is not in the queue any more")
}

/// What was kept of a thread between two runs.
fn restore(state: &mut State, meta: ThreadMeta) {
    state.is_placed = meta.is_placed;
    state.thread.project = meta.project;
    state.draft = meta.draft;
    state.options = meta.options.as_ref().map_or_default(choices::read);
    state.restore_queue(meta.queue);
}

fn gone() -> BackendError {
    BackendError::new(
        ErrorKind::NotFound,
        "The conversation is no longer on the disk. Start a new thread",
    )
}

/// Runs on a thread of its own until the session or the backend ends.
fn listen(shared: &Weak<Shared>, talk: &Weak<Talk>, number: u64, events: Events) {
    for event in block_on_stream(events) {
        let (Some(shared), Some(talk)) = (shared.upgrade(), talk.upgrade()) else {
            return;
        };
        shared.hear(&talk, number, event);
    }
}

/// The transcript of a stored conversation and of its subagents.
fn transcript(
    messages: &[Message],
    mut agents: Vec<Vec<Message>>,
) -> TranscriptReader {
    let mut reader = TranscriptReader::stored(messages);
    // The place of one inside of another is known only after that one, and they come in no order.
    loop {
        let before = agents.len();
        agents.retain(|agent| {
            let has_place = reader.place_of_subagent(agent).is_some();
            if has_place {
                reader.read_subagent(agent);
            }
            !has_place
        });
        if agents.is_empty() || agents.len() == before {
            break;
        }
    }
    if !agents.is_empty() {
        // Claude Code uses them for its own work too, such as for a compaction.
        tracing::debug!(
            count = agents.len(),
            "subagents without a call are left out"
        );
    }
    reader
}
