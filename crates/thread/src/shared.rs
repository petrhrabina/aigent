//! What the conversations share: the threads that the window was told about, and the way their state is
//! changed, kept and told. The text of a message is in no log.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::{Arc, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use claude_agent::{
    About, Conversation, Event, Events, Message, Options, Page, Priority,
    SystemPrompt,
};
use crossbeam_channel::Sender;
use futures::executor::block_on_stream;
use page::LocalPages;
use parking_lot::Mutex;
use serde_json::json;
use workspace::{LocalStore, WorkspaceId};
use worktree::{Folder, Tenant, repository};

use crate::choices::{self, Choices};
use crate::claude::{Account, Fault, PROFILE, within};
use crate::page_tools::{self, Reader};
use crate::queue::{Next, Queued, joined};
use crate::table::{Meta, Table};
use crate::talk::{self, NEW_THREAD, NOT_SENT, STOPPED, State, Talk};
use crate::{
    ChatOption, ChatOptions, ClaudeState, Error, Mode, Model, News, ProfileId,
    Setup, Thread, ThreadId, ThreadStatus, closest,
};

/// How long a list and a stored conversation may take, also a big one on a busy computer.
pub(crate) const READING: Duration = Duration::from_secs(60);

/// How long Claude Code may start. It starts the servers of the person's settings too.
const OPENING: Duration = Duration::from_secs(60);

/// How long the smaller calls may take.
pub(crate) const CALL: Duration = Duration::from_secs(20);

pub(crate) struct Shared {
    pub(crate) account: Account,
    pub(crate) table: Table,
    pub(crate) worktrees: worktree::LocalStore,
    pub(crate) events: events::Sender<News>,
    pages: Option<Arc<LocalPages>>,
    /// All that the window was told about.
    pub(crate) talks: Mutex<HashMap<ThreadId, Arc<Talk>>>,
    /// The one in sight.
    pub(crate) watched: Mutex<Option<ThreadId>>,
    pub(crate) choices: Mutex<Choices>,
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

impl Shared {
    /// Without the threads there is nothing to come back to, and the next wait of the keeper is the end.
    pub(crate) fn start(setup: Setup) -> Result<Arc<Self>, Error> {
        let (keeper, woken) = crossbeam_channel::unbounded();
        let shared = Arc::new_cyclic(|this| Self {
            account: Account::new(setup.settings, setup.environment, setup.chosen),
            choices: Mutex::new(Choices::load(&setup.database)),
            table: Table(setup.database),
            worktrees: setup.worktrees,
            events: events::Sender::default(),
            pages: setup.pages,
            talks: Mutex::default(),
            watched: Mutex::default(),
            keeper,
            this: this.clone(),
        });
        let tidied = Arc::downgrade(&shared);
        let tenant: Weak<Self> = tidied.clone();
        shared.worktrees.let_to(tenant);
        let tidy = move || tidied.upgrade()?.tidy();
        keeper::start("idle threads of Claude", woken, tidy).map_err(|error| {
            Error::NoThread {
                what: "The threads cannot be used",
                source: Arc::new(error),
            }
        })?;
        Ok(shared)
    }

    /// Lets the queues go on that have waited long enough, marks the thread in sight as read and closes the
    /// Claude of a thread that nobody looks at and that has done nothing for long enough: each is a process
    /// of hundreds of megabytes. Returns when to look again.
    fn tidy(&self) -> Option<Instant> {
        let watched = self.watched.lock().clone();
        let talks: Vec<_> = self.talks.lock().values().cloned().collect();
        let (now, mut next) = (Instant::now(), None);
        for talk in talks {
            let mut state = talk.state.lock();
            if let Some(alarm) = state.alarm() {
                next = Some(next.map_or(alarm, |next: Instant| next.min(alarm)));
            } else if state.is_due() {
                drop(state);
                self.go_on_apart(&talk);
                state = talk.state.lock();
            } else if state.thread.status != state.status() {
                // Only the time has passed, and the queue waits for the user now.
                drop(state);
                self.change(&talk, |_| {});
                state = talk.state.lock();
            }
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

    pub(crate) fn wake_keeper(&self) {
        if self.keeper.send(()).is_err() {
            tracing::error!("the thread that closes idle conversations has ended");
        }
    }

    pub(crate) fn talk(&self, id: &ThreadId) -> Result<Arc<Talk>, Error> {
        let known = self.talks.lock().get(id).cloned();
        known.ok_or_else(|| Error::Unknown(id.clone()))
    }

    pub(crate) fn talks_of(&self, workspace: &WorkspaceId) -> Vec<Arc<Talk>> {
        let mut talks: Vec<_> = self.talks.lock().values().cloned().collect();
        talks.retain(|it| it.state.lock().workspace == *workspace);
        talks
    }

    pub(crate) fn add(
        &self,
        workspace: &WorkspaceId,
        thread: Thread,
        is_new: bool,
    ) -> Arc<Talk> {
        let talk = Arc::new(Talk::new(workspace.clone(), thread, is_new));
        self.talks.lock().insert(talk.id.clone(), talk.clone());
        talk
    }

    pub(crate) fn blank(id: ThreadId, cwd: &Path) -> Thread {
        Thread {
            id,
            profile: ProfileId::new(PROFILE),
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
    pub(crate) fn change<T>(
        &self,
        talk: &Talk,
        change: impl FnOnce(&mut State) -> T,
    ) -> T {
        let is_watched = self.watched.lock().as_ref() == Some(&talk.id);
        let mut state = talk.state.lock();
        let before = state.thread.clone();
        let (had_work, alarm) = (state.has_work(), state.alarm());
        let result = change(&mut state);

        state.thread.status = state.status();
        let is_over = |it| matches!(it, ThreadStatus::Idle | ThreadStatus::Failed);
        if !is_over(before.status) && is_over(state.thread.status) && !is_watched {
            state.thread.unread = true;
            state.is_unsaved = true;
        }
        // Sent under the lock, so that they come in the order of the changes.
        self.events.send(&News::Changed(talk.id.clone()));
        if state.thread != before {
            self.events.send(&News::Listed {
                workspace: state.workspace.clone(),
                thread: state.thread.clone(),
                was: before.status,
            });
        }
        let is_unsaved = std::mem::take(&mut state.is_unsaved);
        let is_later = state.alarm().is_some_and(|it| Some(it) != alarm);
        let may_rest = had_work && !state.has_work();
        drop(state);

        if is_unsaved {
            self.save(talk);
        }
        if may_rest || is_later {
            self.wake_keeper();
        }
        result
    }

    fn save(&self, talk: &Talk) {
        let _saving = talk.saving.lock();
        let meta = talk.state.lock().meta();
        if let Err(error) = self.table.set(&meta) {
            tracing::error!(
                thread = talk.id.as_str(),
                error = &error as &dyn std::error::Error,
                "the draft and the state of a thread are not saved"
            );
        }
    }

    /// Puts what is on the disk together with what is known of the threads that are open.
    pub(crate) fn take_over(
        &self,
        workspace: &WorkspaceId,
        cwd: &Path,
        stored: &[Conversation],
        metas: Vec<Meta>,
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
                if let Err(error) = self.table.remove(&id) {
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
                let of = closest(&state.thread.cwd, folders, |it| &it.cwd);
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
    pub(crate) fn keep_folders(
        &self,
        workspace: &WorkspaceId,
        main: &Path,
        known: &[Folder],
        now: &[repository::Found],
    ) {
        let talks = self.talks_of(workspace);
        let mut folders: HashSet<_> = talks
            .iter()
            .map(|it| {
                let cwd = it.state.lock().thread.cwd.clone();
                // Claude can have gone to a folder inside of the worktree.
                let of = closest(&cwd, now, |it| &it.path);
                of.map_or(cwd, |it| it.path.clone())
            })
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
    pub(crate) fn read(&self, talk: &Talk) -> Result<(), Error> {
        let _reading = talk.reading.lock();
        {
            let mut state = talk.state.lock();
            if state.reader.is_some() {
                return Ok(());
            }
            if state.is_new {
                state.reader = Some(transcript::Reader::default());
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
    pub(crate) fn open(&self, talk: &Arc<Talk>) -> Result<(), Error> {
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

    fn open_session(&self, talk: &Arc<Talk>) -> Result<(), Error> {
        let (cwd, is_new, chosen) = {
            let state = talk.state.lock();
            let cwd = state.thread.cwd.clone();
            (cwd, state.is_new, state.options.clone())
        };
        if !cwd.is_dir() {
            return Err(Error::NoFolder(cwd));
        }
        // A new one that has ended soon need not be on the disk, though it was started already.
        let stored = self.stored(&talk.id);
        let stored = stored.map_err(|it| it.told("Claude cannot start"))?;
        if stored.is_none() && !is_new {
            return Err(Error::Gone);
        }
        let id = talk.id.to_string();
        let mut options = Options {
            cwd: Some(cwd),
            system_prompt: Some(SystemPrompt::ClaudeCode {
                append: chosen.system.as_ref().map(|it| it.as_str().to_string()),
            }),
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
        // Without it nobody tells that all is done, also what Claude does by itself.
        let states = json!({ "CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS": "1" });
        options.other.insert("env".into(), states);
        match stored {
            Some(_) => options.resume = Some(id),
            None => {
                options.other.insert("sessionId".into(), json!(id));
            }
        }
        if let Some(pages) = &self.pages {
            let (shared, talk) = (self.this.clone(), Arc::downgrade(talk));
            let reader = move || match (shared.upgrade(), talk.upgrade()) {
                (Some(shared), Some(talk)) => shared.reader(&talk),
                _ => Err(Error::Gone),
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
        let (taken, mut notes) = self.learn_models(&about, &chosen);
        if taken != chosen {
            unchoose(&session, &chosen, &taken)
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
            if taken != chosen {
                state.options.model.clone_from(&taken.model);
                state.options.effort.clone_from(&taken.effort);
                state.is_unsaved = true;
            }
            // The settings of the organization can forbid a mode.
            if let Some(mode) = mode.filter(|it| *it != chosen.mode) {
                notes.push(format!(
                    "Claude did not take the mode {}, it works in {}",
                    chosen.mode.name(),
                    mode.name()
                ));
            }
            if !notes.is_empty() {
                state.note = Some(notes.join(". "));
            }
            state.mode_is(mode.unwrap_or(chosen.mode));
            state.session_number
        });
        // Each one has a thread that waits for what its Claude says, and ends with it.
        let (shared, talk) = (self.this.clone(), Arc::downgrade(talk));
        let listening = thread::Builder::new()
            .name("a thread of Claude".into())
            .spawn(move || listen(&shared, &talk, number, events));
        listening.map_err(|error| Error::NoThread {
            what: "Claude cannot be listened to",
            source: Arc::new(error),
        })?;
        // The user can be elsewhere already.
        self.wake_keeper();
        Ok(())
    }

    /// Whose pages the thread reads now: in a worktree those of its project, whatever the user has said of
    /// the thread.
    fn reader(&self, talk: &Talk) -> Result<Reader, Error> {
        let (workspace, cwd, placed) = {
            let state = talk.state.lock();
            let placed = state.is_placed.then(|| state.thread.project.clone());
            (state.workspace.clone(), state.thread.cwd.clone(), placed)
        };
        let main = LocalStore::new(self.table.0.clone()).find(&workspace)?;
        let folders = self.worktrees.folders(&main.cwd)?;
        let of_folder = closest(&cwd, &folders, |row| &row.cwd);
        let of_folder = of_folder.and_then(|row| row.project.clone());
        let project = match placed {
            // Only a worktree that is still there goes before the word of the user.
            Some(placed) => {
                let now = repository::list(&main.cwd).map_err(|error| {
                    Error::NoWorktrees(Arc::new(io::Error::other(error)))
                })?;
                if now.iter().any(|it| cwd.starts_with(&it.path)) {
                    of_folder
                } else {
                    placed
                }
            }
            None => of_folder,
        };
        Ok(Reader { workspace, project })
    }

    /// Keeps what Claude Code has said it offers. Returns the options with what it takes of the chosen ones, and
    /// what the user should know of the rest.
    fn learn_models(
        &self,
        about: &About,
        chosen: &ChatOptions,
    ) -> (ChatOptions, Vec<String>) {
        let known = self.choices.lock().models.clone();
        let model = chosen.model.as_deref();
        let (models, is_there) = choices::models_of(about, &known, model);
        let (mut taken, mut notes) = (chosen.clone(), Vec::new());
        taken.model = model
            .filter(|_| is_there)
            .map(|it| choices::listed_as(&models, it));
        if let Some(name) = model.filter(|_| !is_there) {
            let old = known.iter().find(|it| it.value == name);
            let name = old.map_or(name, |it| &it.name);
            let since = if old.is_some() { "no longer" } else { "not" };
            notes.push(format!(
                "The model {name} is {since} offered, Claude uses the default one"
            ));
        }
        if let Err(Error::NotTaken { reason, .. }) = offered_effort(&taken, &models)
        {
            taken.effort = None;
            notes.push(format!("Claude did not take the effort: {reason}"));
        }
        let is_new = !models.is_empty() && *known != models;
        if is_new || taken != *chosen {
            self.know(|known| {
                if is_new {
                    known.models = Arc::new(models);
                }
                if known.model == chosen.model {
                    known.model.clone_from(&taken.model);
                }
                if known.effort == chosen.effort {
                    known.effort.clone_from(&taken.effort);
                }
            });
        }
        (taken, notes)
    }

    /// Changes what is known of the choices, also for the next start.
    pub(crate) fn know(&self, change: impl FnOnce(&mut Choices)) {
        let mut choices = self.choices.lock();
        change(&mut choices);
        // Under the lock, so that the last write is the last state.
        if let Err(error) = choices.save(&self.table.0) {
            tracing::error!(
                error = &error as &dyn std::error::Error,
                "the choices for the next threads are not saved"
            );
        }
    }

    /// Sends the messages of the queue whose time has come.
    pub(crate) fn go_on(&self, talk: &Arc<Talk>) {
        let next = self.change(talk, State::go_on);
        self.follow(talk, next);
    }

    /// The same for who cannot wait for Claude.
    fn go_on_apart(&self, talk: &Arc<Talk>) {
        let (shared, known) = (self.this.clone(), talk.clone());
        let going = thread::Builder::new()
            .name("the queue of a thread".into())
            .spawn(move || {
                if let Some(shared) = shared.upgrade() {
                    shared.go_on(&known);
                }
            });
        if let Err(error) = going {
            tracing::error!(
                thread = talk.id.as_str(),
                error = &error as &dyn std::error::Error,
                "the queue cannot go on"
            );
            self.change(talk, |state| state.queue.hold(NOT_SENT));
        }
    }

    /// Does what the queue wants, and what it wants after that.
    fn follow(&self, talk: &Arc<Talk>, mut next: Option<Next>) {
        while let Some(now) = next {
            let sent = match now {
                Next::Begin(messages) => {
                    self.deliver_or_return(talk, &joined(&messages))
                }
                Next::HandOver { id, text } => self.hand_over(talk, id, text),
            };
            if let Err(error) = sent {
                // It is in the queue again, which says why it waits.
                tracing::warn!(
                    thread = talk.id.as_str(),
                    error = &error as &dyn std::error::Error,
                    "a message of the queue was not sent"
                );
            }
            next = self.change(talk, State::go_on);
        }
    }

    /// Gives Claude Code a message for the turn that runs. It stays in the queue until Claude reads it.
    fn hand_over(
        &self,
        talk: &Arc<Talk>,
        id: u64,
        text: String,
    ) -> Result<(), Error> {
        // What Claude Code says of it must not come before its name is known.
        let _order = talk.order.lock();
        let session = {
            let state = talk.state.lock();
            // It can be stopped or taken out just now.
            let is_wanted = state.queue.held.is_none();
            let is_here = state.queue.find(id).is_some();
            state.session.clone().filter(|_| is_wanted && is_here)
        };
        let Some(session) = session else {
            self.change(talk, |state| state.queue.given_back(id));
            return Ok(());
        };
        let sent = within(CALL, async move {
            session.send_with(text, Priority::Next).await
        });
        match sent {
            Ok(name) => {
                let is_held = self.change(talk, |state| {
                    state.queue.given(id, name.clone());
                    state.queue.held.is_some()
                });
                // The stop can have come before it.
                if is_held {
                    self.take_back(talk, id)?;
                }
                Ok(())
            }
            Err(error) => {
                self.change(talk, |state| {
                    state.queue.given_back(id);
                    state.queue.hold(NOT_SENT);
                });
                Err(error.told("The message was not sent"))
            }
        }
    }

    /// Asks Claude Code to forget a message that it was handed. [`Talk::order`] has to be held, so that the
    /// answer comes before what Claude Code says of it.
    fn take_back(&self, talk: &Talk, id: u64) -> Result<(), Error> {
        let (session, name) = {
            let state = talk.state.lock();
            let queued = state.queue.find(id).ok_or(Error::NotQueued)?;
            let name = queued.given_as().map(str::to_string);
            (state.session.clone(), name)
        };
        let Some((session, name)) = session.zip(name) else {
            return Ok(());
        };
        let taken = within(CALL, async move { session.cancel(&name).await });
        let is_back = match taken {
            Ok(is_back) => is_back,
            // It reads nothing any more.
            Err(fault) if fault.is_end() => true,
            Err(fault) => return Err(fault.told("The message was not taken back")),
        };
        if !is_back {
            return Err(Error::AlreadyRead);
        }
        self.change(talk, |state| state.queue.given_back(id));
        Ok(())
    }

    /// Takes a message out of the queue, also from Claude Code.
    pub(crate) fn take_queued(&self, talk: &Talk, id: u64) -> Result<String, Error> {
        let taken = self.change(talk, |state| {
            let is_given = state.queue.find(id).is_some_and(Queued::is_given);
            (!is_given).then(|| state.take_queued(id))
        });
        if let Some(taken) = taken {
            return taken.ok_or(Error::NotQueued);
        }
        let _order = talk.order.lock();
        self.take_back(talk, id)?;
        let taken = self.change(talk, |state| state.take_queued(id));
        taken.ok_or(Error::NotQueued)
    }

    /// Sends a message that begins a turn.
    pub(crate) fn deliver_or_return(
        &self,
        talk: &Arc<Talk>,
        text: &str,
    ) -> Result<(), Error> {
        let sent = self.deliver(talk, text);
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

    fn deliver(&self, talk: &Arc<Talk>, text: &str) -> Result<(), Error> {
        let mut is_repeated = false;
        loop {
            self.open(talk)?;
            let _order = talk.order.lock();
            let (session, is_cancelled) = {
                let state = talk.state.lock();
                (state.session.clone(), state.is_cancelled)
            };
            if is_cancelled {
                return Err(Error::Stopped);
            }
            let sent = match session {
                Some(session) => {
                    let text = text.to_string();
                    within(CALL, async move { session.send(text).await })
                }
                None => Err(claude_agent::Error::Ended.into()),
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
                (returned, state.go_on())
            });
            self.give_back(talk, returned);
            next
        };
        self.follow(talk, next);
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
    pub(crate) fn give_back(&self, talk: &Talk, text: Option<String>) {
        if let Some(text) = text {
            let thread = talk.id.clone();
            self.events.send(&News::Returned { thread, text });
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

    fn stored(&self, id: &ThreadId) -> Result<Option<Conversation>, Fault> {
        let id = id.to_string();
        self.account.call(CALL, move |claude| {
            let (conversations, id) = (claude.conversations(None), id.clone());
            async move { conversations.get(&id).await }
        })
    }

    pub(crate) fn store_title(
        &self,
        id: &ThreadId,
        title: &str,
    ) -> Result<(), Error> {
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
    pub(crate) fn gone_or(&self, id: &ThreadId, fault: Fault, what: &str) -> Error {
        let is_refused =
            matches!(fault, Fault::Claude(claude_agent::Error::Refused(_)));
        if is_refused && matches!(self.stored(id), Ok(None)) {
            return Error::Gone;
        }
        fault.told(what)
    }
}

/// Tells a Claude that has just started to forget those of the `chosen` options that it does not offer.
fn unchoose(
    session: &Arc<claude_agent::Session>,
    chosen: &ChatOptions,
    taken: &ChatOptions,
) -> Result<(), Fault> {
    let (session, has_model) = (session.clone(), taken.model.is_some());
    let has_effort = taken.effort == chosen.effort;
    within(CALL, async move {
        if !has_model {
            session.set_model(None).await?;
        }
        if has_effort {
            return Ok(());
        }
        session.apply_settings(json!({ "effortLevel": null })).await
    })
}

/// The options after the change. What the new model does not know goes back to its own.
pub(crate) fn changed(
    mut options: ChatOptions,
    option: &ChatOption,
    models: &[Model],
) -> Result<ChatOptions, Error> {
    match option {
        ChatOption::Mode(mode) => {
            if !Mode::OFFERED.contains(mode) {
                return Err(Error::Mode(mode.name()));
            }
            options.mode = *mode;
        }
        ChatOption::Model(model) => {
            let model = model.as_deref().filter(|it| *it != Model::DEFAULT);
            options.model = model.map(|it| choices::listed_as(models, it));
            let model = model_of(&options, models);
            options.effort = options
                .effort
                .filter(|effort| model.is_none_or(|it| it.efforts.contains(effort)));
        }
        ChatOption::Effort(effort) => options.effort.clone_from(effort),
    }
    Ok(options)
}

fn model_of<'a>(options: &ChatOptions, models: &'a [Model]) -> Option<&'a Model> {
    let name = options.model.as_deref().unwrap_or(Model::DEFAULT);
    choices::model_named(models, name)
}

fn offered_effort(options: &ChatOptions, models: &[Model]) -> Result<(), Error> {
    let model = model_of(options, models);
    match (&options.effort, model) {
        (Some(effort), Some(model)) if !model.efforts.contains(effort) => {
            Err(Error::NotTaken {
                what: "effort",
                reason: format!("{} does not have {effort}", model.name),
            })
        }
        _ => Ok(()),
    }
}

/// An error when the running Claude has said that it does not offer what was chosen last. It takes any name of
/// a model, and the next message would fail.
pub(crate) fn offered(
    options: &ChatOptions,
    option: &ChatOption,
    models: &[Model],
) -> Result<(), Error> {
    let model = model_of(options, models);
    match option {
        ChatOption::Model(Some(name)) if model.is_none() && !models.is_empty() => {
            Err(Error::NotTaken {
                what: option_name(option),
                reason: format!("it does not offer {name}"),
            })
        }
        ChatOption::Effort(_) => offered_effort(options, models),
        ChatOption::Mode(Mode::Auto) => match model {
            Some(model) if !model.has_auto => Err(Error::NotTaken {
                what: option_name(option),
                reason: format!("{} does not have it", model.name),
            }),
            _ => Ok(()),
        },
        ChatOption::Model(_) | ChatOption::Mode(_) => Ok(()),
    }
}

pub(crate) fn option_name(option: &ChatOption) -> &'static str {
    match option {
        ChatOption::Mode(_) => "mode",
        ChatOption::Model(_) => "model",
        ChatOption::Effort(_) => "effort",
    }
}

/// Claude can say no with a reason, which is no fault.
pub(crate) fn not_changed(what: &'static str, fault: Fault) -> Error {
    match fault {
        Fault::Claude(claude_agent::Error::Refused(reason)) => {
            Error::NotTaken { what, reason }
        }
        fault => fault.told(&format!("The {what} was not changed")),
    }
}

/// What was kept of a thread between two runs.
fn restore(state: &mut State, meta: Meta) {
    state.is_placed = meta.is_placed;
    state.thread.project = meta.project;
    state.draft = meta.draft;
    state.options = meta.options.as_ref().map_or_default(choices::read);
    state.restore_queue(meta.queue);
}

/// Runs on a thread of its own until the session ends or nobody has the conversations.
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
) -> transcript::Reader {
    let mut reader = transcript::Reader::stored(messages);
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
