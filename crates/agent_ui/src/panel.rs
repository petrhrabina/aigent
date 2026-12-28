//! The state of the panel: its threads, the one that is shown, and the way of all of them to
//! the bridge.
//!
//! [`AgentPanelData`] holds reactive signals but needs no view and no window: feed it
//! [`bridge::Event`]s with [`AgentPanelData::handle_event`] and read the signals or
//! [`ThreadData::snapshot`].

mod edit;

use std::{
    cell::RefCell,
    collections::{HashSet, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use bridge::session::{ContentBlock, PermissionOptionId, SessionId};
use bridge::{
    Ask, Event, Notification, RpcError,
    agent::{
        Archive, Cancel, Cancelled, Close, Load, Permission, Prompt, Question,
        QuestionOutcome, Rename, StopTask, Thread, Threads as ListThreads,
    },
};
use floem::reactive::{
    Effect, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith,
};

use crate::{
    backend::{ThreadBackend, answer, request},
    compose::{Compose, ListFiles},
    input::InputHandle,
    message::Message,
    question::QuestionData,
    setup::{AgentStore, AskedOnce, Chosen, Picker, Setup},
    thread::{Asked, Bar, ThreadData, ThreadKey, ThreadPhase},
    threads::{PanelKey, ThreadInfo, Threads},
    transcript::ToolCallEntry,
};

mod compose;
mod queue;
mod setup;

/// Default for [`AgentPanelOptions::coalesce`].
const DEFAULT_COALESCE: Duration = Duration::from_millis(30);

/// How many events of threads whose id is not known yet are kept.
const MAX_STASHED_EVENTS: usize = 256;

/// How many threads are listed at once.
const PAGE: u32 = 50;

/// The error of the bridge for a thread it does not have open.
const NOT_OPEN: i64 = -32001;

/// Settings of an [`AgentPanelData`].
#[derive(Debug, Clone)]
pub struct AgentPanelOptions {
    /// The folder of the project of new threads; must be absolute.
    pub cwd: PathBuf,
    /// Streamed text is written to its signal at most once per this
    /// interval. `None` writes every chunk at once: use it without a running
    /// floem application (the interval needs the application's timers).
    pub coalesce: Option<Duration>,
    /// Keeps the choices of the user; `None` forgets them with the panel.
    pub store: Option<Rc<dyn AgentStore>>,
    /// The threads of all projects, when more panels share them; `None` is for a panel alone.
    pub threads: Option<Threads>,
}

impl AgentPanelOptions {
    /// Options for threads in `cwd` with the default coalescing interval.
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: cwd.into(),
            coalesce: Some(DEFAULT_COALESCE),
            store: None,
            threads: None,
        }
    }

    /// The same options without coalescing, for use without an application.
    pub fn immediate(mut self) -> Self {
        self.coalesce = None;
        self
    }
}

struct Inner {
    last_key: u64,
    /// Every thread that was shown or used, the one that is shown too.
    open: Vec<ThreadData>,
    /// The scope of a thread that was closed. It is disposed with the next one: by then no view
    /// reads its signals any more.
    retired: Option<Scope>,
    /// Events of threads that are being made, whose ids are not known yet.
    stash: Vec<Event>,
    input: Option<InputHandle>,
    title_input: Option<InputHandle>,
    asked: AskedOnce,
    /// New threads that are opened once the accounts are known.
    need_profiles: Vec<ThreadData>,
    list_files: Option<ListFiles>,
    /// The files are being listed.
    is_listing: bool,
    /// What is written will be kept in a moment.
    keeps_soon: bool,
    /// The last id given to a queued message.
    last_queued: u64,
}

/// The model of the agent panel. Cheap to clone; all clones share the state.
///
/// Must be created and used on the UI thread.
#[derive(Clone)]
pub struct AgentPanelData {
    /// The thread that is shown.
    pub active: RwSignal<ThreadData>,
    /// Whether the threads of the project are listed over the transcript.
    pub(crate) menu_open: RwSignal<bool>,
    /// The thread that is being given another title in the list.
    pub renaming: RwSignal<Option<Thread>>,
    /// Whether the user can see the panel.
    pub shown: RwSignal<bool>,
    /// The stored thread that was shown last and its title, to show it again after a restart.
    pub last: RwSignal<Option<(SessionId, String)>>,
    pub(crate) threads: Threads,
    pub(crate) setup: Setup,
    key: PanelKey,
    pub(crate) compose: Compose,
    scope: Scope,
    options: Rc<AgentPanelOptions>,
    backend: Rc<dyn ThreadBackend>,
    inner: Rc<RefCell<Inner>>,
}

impl std::fmt::Debug for AgentPanelData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentPanelData")
            .field("active", &self.active.get_untracked())
            .finish_non_exhaustive()
    }
}

impl AgentPanelData {
    /// Creates the model with a new thread. Its signals live in `cx`; nothing is started.
    pub fn new(
        cx: Scope,
        backend: Rc<dyn ThreadBackend>,
        options: AgentPanelOptions,
    ) -> Self {
        let preferred = options.store.as_ref().and_then(|store| store.profile());
        let first = ThreadData::new(
            cx.create_child(),
            ThreadKey(0),
            options.cwd.clone(),
            None,
            options.coalesce,
        );
        let threads = options.threads.unwrap_or_else(|| Threads::new(cx));
        let this = Self {
            active: cx.create_rw_signal(first.clone()),
            menu_open: cx.create_rw_signal(false),
            renaming: cx.create_rw_signal(None),
            shown: cx.create_rw_signal(true),
            last: cx.create_rw_signal(None),
            setup: Setup::new(cx, preferred.clone()),
            threads,
            key: threads.panel(),
            compose: Compose::new(cx),
            scope: cx,
            options: Rc::new(options),
            backend,
            inner: Rc::new(RefCell::new(Inner {
                last_key: 0,
                open: vec![first],
                retired: None,
                stash: Vec::new(),
                input: None,
                title_input: None,
                asked: AskedOnce::default(),
                need_profiles: Vec::new(),
                list_files: None,
                is_listing: false,
                keeps_soon: false,
                last_queued: 0,
            })),
        };
        this.thread().profile.set(preferred);
        this.restore_draft(&this.thread());
        let seen = this.clone();
        let (active, last) = (this.active, this.last);
        cx.enter(|| {
            Effect::new(move |_| {
                if seen.shown.get()
                    && let Some(id) = seen.active.get().id.get()
                {
                    seen.threads.seen(&id);
                }
            });
            // One without a title has no message, so it is not stored.
            Effect::new(move |_| {
                let thread = active.get();
                if let Some(id) = thread.id.get()
                    && let Some(title) = thread.title.get()
                    && last.with_untracked(|last| {
                        last.as_ref() != Some(&(id.clone(), title.clone()))
                    })
                {
                    last.set(Some((id, title)));
                }
            });
        });
        this
    }

    /// The scope the model was created in.
    pub(crate) fn scope(&self) -> Scope {
        self.scope
    }

    /// The folder of the project of new threads.
    pub(crate) fn cwd(&self) -> &Path {
        &self.options.cwd
    }

    fn thread(&self) -> ThreadData {
        self.active.get_untracked()
    }

    fn find(&self, id: &SessionId) -> Option<ThreadData> {
        let inner = self.inner.borrow();
        // The newest first: an agent that was started again may count its threads from one.
        inner.open.iter().rfind(|thread| thread.is(id)).cloned()
    }

    /// Whether `thread` was not closed meanwhile: its signals are gone soon after.
    fn is_kept(&self, thread: &ThreadData) -> bool {
        let inner = self.inner.borrow();
        inner.open.iter().any(|open| open.key == thread.key)
    }

    fn all(&self) -> Vec<ThreadData> {
        self.inner.borrow().open.clone()
    }

    // -- which thread is shown -----------------------------------------------

    /// Shows a new thread. Nothing is started for it until it is used.
    pub fn new_thread(&self) {
        self.menu_open.set(false);
        if self.thread().is_blank() && *self.thread().cwd == *self.options.cwd {
            return;
        }
        // One that was left with something written in it goes on.
        let account = Effect::untrack(|| self.setup.next_account());
        let left = self.all().into_iter().find(|thread| {
            thread.is_blank()
                && !Self::is_unused(thread)
                && *thread.cwd == *self.options.cwd
                && thread.profile.get_untracked() == account
        });
        let thread =
            left.unwrap_or_else(|| self.add(self.options.cwd.clone(), None));
        self.show(thread);
    }

    /// Shows the stored thread `id` of the project with its title. It is loaded once the user
    /// turns to it.
    pub fn restore(&self, id: SessionId, title: String) {
        let thread = self.add(self.options.cwd.clone(), Some(id));
        thread.title.set(Some(title));
        self.show(thread);
    }

    /// Whether the user picks another thread, or an account for one, so that the shown one may
    /// not be needed. Reactive.
    pub fn is_leaving(&self) -> bool {
        self.menu_open.get()
            || self
                .setup
                .picking
                .with(|of| of.is_some_and(|of| of.what == Picker::Profile))
    }

    /// The threads that ended a turn the user has not seen.
    pub fn unread(&self) -> RwSignal<HashSet<SessionId>> {
        self.threads.unread()
    }

    /// Shows the stored thread `id` of the project at `cwd` and reads its history if that was
    /// not done yet.
    pub fn open_thread(&self, cwd: &Path, id: &SessionId) {
        let thread = self.find(id).unwrap_or_else(|| {
            let thread = self.add(cwd.to_path_buf(), Some(id.clone()));
            if let Some(known) = self.threads.find(id) {
                thread.title.set(Some(known.title));
                thread.profile.set(known.profile);
                thread.status.set(known.status);
            }
            thread
        });
        self.show(thread.clone());
        self.ensure_open(&thread);
    }

    fn add(&self, cwd: PathBuf, id: Option<SessionId>) -> ThreadData {
        let account = match id {
            None => Effect::untrack(|| self.setup.next_account()),
            Some(_) => None,
        };
        let mut inner = self.inner.borrow_mut();
        inner.last_key += 1;
        let thread = ThreadData::new(
            self.scope.create_child(),
            ThreadKey(inner.last_key),
            cwd,
            id,
            self.options.coalesce,
        );
        inner.open.push(thread.clone());
        thread.profile.set(account);
        drop(inner);
        if thread.id.with_untracked(Option::is_some) {
            self.restore_draft(&thread);
        }
        thread
    }

    fn show(&self, thread: ThreadData) {
        let before = self.thread();
        if before.key == thread.key {
            return;
        }
        self.close_picker();
        let input = self.input();
        if let Some(input) = &input {
            before.unsent.draft.set(Effect::untrack(|| (input.text)()));
        }
        self.keep(&before);
        self.compose.recalled.set(None);
        self.compose.problem.set(None);
        self.active.set(thread.clone());
        if let Some(input) = input {
            (input.set)(&thread.unsent.draft.get_untracked());
        }
        // One that is being opened is closed once it is.
        if Self::is_unused(&before)
            && before.phase.get_untracked() != ThreadPhase::Opening
        {
            self.close(&before);
        }
    }

    fn is_unused(thread: &ThreadData) -> bool {
        let unsent = thread.unsent;
        thread.is_blank()
            && unsent.draft.with_untracked(String::is_empty)
            && unsent.images.with_untracked(Vec::is_empty)
    }

    /// Forgets the thread, which is not shown, and ends its agent.
    fn close(&self, thread: &ThreadData) {
        let retired = {
            let mut inner = self.inner.borrow_mut();
            inner.open.retain(|open| open.key != thread.key);
            inner.retired.replace(thread.scope())
        };
        if let Some(retired) = retired {
            retired.dispose();
        }
        if thread.phase.get_untracked() == ThreadPhase::Open
            && let Some(id) = thread.id.get_untracked()
        {
            request(&*self.backend, &Close { thread: id }, |closed| {
                if let Err(err) = closed {
                    tracing::warn!("agent_ui: a thread was not closed: {err}");
                }
            });
        }
    }

    /// The panel and its bridge are no more: nothing runs in it. Its view may still be there.
    pub fn closed(&self) {
        self.threads.closed(self.key);
    }

    /// How many of its threads do something, whether they are shown or not.
    pub fn working(&self) -> usize {
        let is_working = |thread: &ThreadData| thread.is_working();
        Effect::untrack(|| self.all().iter().filter(|of| is_working(of)).count())
    }

    // -- the list ------------------------------------------------------------

    /// Shows the threads of the project over the transcript, or the transcript again.
    pub fn toggle_menu(&self) {
        let open = !self.menu_open.get_untracked();
        self.menu_open.set(open);
        self.renaming.set(None);
        self.close_picker();
        if open {
            self.list_threads(&self.options.cwd, false);
        }
    }

    /// The threads of the project at `cwd` that are known, the newest first. Reactive.
    pub fn threads_of(&self, cwd: &Path) -> Vec<ThreadInfo> {
        self.threads.infos(cwd)
    }

    /// Asks for the threads of the project at `cwd`, or for those after the ones there are.
    pub fn list_threads(&self, cwd: &Path, more: bool) {
        self.list_threads_then(cwd, more, |_| {});
    }

    /// [`AgentPanelData::list_threads`] for one project after another, each from its first
    /// thread. It ends with the first that cannot be listed: the others could not either.
    pub fn list_projects(&self, mut projects: VecDeque<PathBuf>) {
        let Some(cwd) = projects.pop_front() else {
            return;
        };
        let this = self.clone();
        self.list_threads_then(&cwd, false, move |is_listed| {
            if is_listed {
                this.list_projects(projects);
            }
        });
    }

    /// `then` is told whether it worked, or that they are being listed already.
    fn list_threads_then(
        &self,
        cwd: &Path,
        more: bool,
        then: impl FnOnce(bool) + 'static,
    ) {
        let project = Effect::untrack(|| self.threads.project(cwd));
        if project.loading || (more && project.next.is_none()) {
            return then(true);
        }
        self.threads.listing(cwd, self.key);
        let list = ListThreads {
            cwd: cwd.to_path_buf(),
            limit: Some(PAGE),
            cursor: project.next.filter(|_| more),
        };
        let this = self.clone();
        let cwd = cwd.to_path_buf();
        request(&*self.backend, &list, move |page| {
            let is_listed = page.is_ok();
            let page = page.map_err(|err| err.message);
            this.threads.listed(&cwd, !more, page);
            this.accounts_listed();
            then(is_listed);
        });
    }

    /// Lets the user write another title of a thread in the list.
    pub(crate) fn start_rename(&self, thread: &Thread) {
        self.renaming.set(Some(thread.clone()));
        let input = self.inner.borrow().title_input.clone();
        if let Some(input) = input {
            (input.set)(&thread.title);
            (input.focus)();
        }
    }

    /// Ends what [`AgentPanelData::renaming`] tells; `rename` takes the title that was written.
    pub(crate) fn end_rename(&self, rename: bool) {
        let Some(thread) = self.renaming.get_untracked() else {
            return;
        };
        let input = self.inner.borrow().title_input.clone();
        self.renaming.set(None);
        if let Some(input) = input.filter(|_| rename) {
            let title = Effect::untrack(|| (input.text)());
            self.rename_thread(&thread.cwd, &thread.id, &title);
        }
        if let Some(input) = self.input() {
            (input.focus)();
        }
    }

    /// Gives a thread another title.
    pub fn rename_thread(&self, cwd: &Path, id: &SessionId, title: &str) {
        let title = title.trim();
        if title.is_empty() {
            return;
        }
        let rename = Rename {
            cwd: cwd.to_path_buf(),
            thread: id.clone(),
            title: title.to_string(),
        };
        let this = self.clone();
        let renamed = rename.clone();
        request(&*self.backend, &rename, move |done| match done {
            Ok(_) => {
                this.threads.renamed(&renamed.thread, &renamed.title);
                if let Some(thread) = this.find(&renamed.thread) {
                    thread.title.set(Some(renamed.title));
                }
            }
            Err(err) => this.threads_failed(&renamed.cwd, err),
        });
    }

    /// Takes a thread off the list and ends its agent. Its history stays.
    pub fn archive_thread(&self, cwd: &Path, id: &SessionId) {
        let archive = Archive {
            cwd: cwd.to_path_buf(),
            thread: id.clone(),
        };
        let this = self.clone();
        let archived = archive.clone();
        request(&*self.backend, &archive, move |done| {
            if let Err(err) = done {
                return this.threads_failed(&archived.cwd, err);
            }
            this.threads.archived(&archived);
            let is_last = this.last.with_untracked(|last| {
                last.as_ref().is_some_and(|(id, _)| *id == archived.thread)
            });
            if is_last {
                this.last.set(None);
            }
            if let Some(thread) = this.find(&archived.thread) {
                // The bridge has closed it.
                thread.phase.set(ThreadPhase::Stored);
                if this.thread().key == thread.key {
                    let new = this.add(this.options.cwd.clone(), None);
                    this.show(new);
                }
                this.close(&thread);
            }
        });
    }

    fn threads_failed(&self, cwd: &Path, err: RpcError) {
        self.threads.listed(cwd, false, Err(err.message));
    }

    // -- the thread that is shown --------------------------------------------

    /// Whether the settings say how to start the bridge. Reactive.
    pub(crate) fn is_set_up(&self) -> bool {
        self.backend.is_set_up()
    }

    fn can_start(&self) -> bool {
        Effect::untrack(|| self.is_set_up())
    }

    /// Makes the shown thread ready to be talked to, if it is not: starts the bridge and the
    /// agent, or reads the history of a stored thread.
    pub fn start(&self) {
        self.ensure_open(&self.thread());
    }

    /// The user turns to the shown thread: starts it if that was not tried yet. One that has
    /// failed is started again only by [`AgentPanelData::start`] and by a message.
    pub fn focused(&self) {
        let thread = self.thread();
        if matches!(
            thread.phase.get_untracked(),
            ThreadPhase::New | ThreadPhase::Stored
        ) {
            self.ensure_open(&thread);
        }
    }

    fn ensure_open(&self, thread: &ThreadData) {
        if !self.can_start() {
            return;
        }
        if matches!(
            thread.phase.get_untracked(),
            ThreadPhase::Opening | ThreadPhase::Open
        ) {
            return;
        }
        thread.opening();
        self.ask_profiles();
        let this = self.clone();
        let opening = thread.clone();
        let cwd = thread.cwd.to_path_buf();
        match thread.id.get_untracked() {
            Some(id) => {
                let load = Load {
                    cwd,
                    thread: id,
                    // Its agent is started by the next message.
                    start: Some(false),
                };
                request(&*self.backend, &load, move |opened| {
                    this.opened(&opening, opened);
                });
            }
            None => self.open_new(thread),
        }
    }

    fn opened(
        &self,
        thread: &ThreadData,
        opened: Result<bridge::agent::Opened, RpcError>,
    ) {
        if !self.is_kept(thread) {
            tracing::debug!("agent_ui: a closed thread was opened");
            return;
        }
        let options = opened.map(|opened| {
            thread.id.set(Some(opened.thread));
            opened.options
        });
        let known = options.as_ref().ok().cloned().flatten();
        let is_open = options.is_ok();
        let waiting = thread.opened(options);
        self.want_account(thread);
        if is_open && !thread.is_blank() {
            self.keep(thread);
        }
        let wants_options = thread.wants_options.get_untracked() && known.is_none();
        thread.wants_options.set(false);
        if let Some(options) = known {
            self.options_known(thread, options);
        }
        if let Some(content) = waiting {
            self.prompt(thread, content);
        } else if self.thread().key != thread.key && Self::is_unused(thread) {
            // It was left meanwhile.
            self.close(thread);
        } else if !is_open {
            if self.thread().key == thread.key {
                self.close_picker();
            }
        } else if wants_options {
            self.start_agent(thread);
        } else if thread.runs.get_untracked()
            && !thread.wanted.with_untracked(Chosen::is_empty)
        {
            self.tell_wanted(thread);
        }
        let stash = std::mem::take(&mut self.inner.borrow_mut().stash);
        for event in stash {
            self.handle_event(event);
        }
    }

    /// Sends `text` as the next message of the shown thread, which is opened for it if it is
    /// not open. Returns `false`, doing nothing, when the text is blank, a turn runs or there is no bridge.
    pub fn send(&self, text: &str) -> bool {
        let message = Message {
            text: text.to_string(),
            images: Vec::new(),
        };
        self.send_message(&self.thread(), message)
    }

    fn prompt(&self, thread: &ThreadData, content: Vec<ContentBlock>) {
        let of = thread.clone();
        self.configured(thread, move |this| this.send_prompt(&of, content));
    }

    fn send_prompt(&self, thread: &ThreadData, content: Vec<ContentBlock>) {
        let Some(id) = thread.id.get_untracked() else {
            return;
        };
        let prompt = Prompt {
            thread: id,
            content,
        };
        let this = self.clone();
        let thread = thread.clone();
        let sent = prompt.clone();
        request(&*self.backend, &prompt, move |result| {
            if !this.is_kept(&thread) {
                return;
            }
            let is_closed = matches!(&result, Err(err) if err.code == NOT_OPEN);
            if is_closed && thread.options.with_untracked(Option::is_some) {
                // The bridge was started again since. It is loaded once: a thread that is
                // still not open then is told as an error.
                thread.reopens();
                thread.wait_for_open(sent.content);
                this.ensure_open(&thread);
                return;
            }
            this.turn_ended(&thread, result);
        });
    }

    /// Asks the agent to stop what the shown thread does. What it asked is dismissed at once;
    /// the turn ends when the agent confirms.
    pub fn cancel(&self) {
        let thread = self.thread();
        if !Effect::untrack(|| thread.is_working()) {
            return;
        }
        if thread.phase.get_untracked() != ThreadPhase::Open {
            return;
        }
        let Some(id) = thread.id.get_untracked() else {
            return;
        };
        thread.cancel_asked();
        request(&*self.backend, &Cancel { thread: id }, move |cancelled| {
            if let Err(err) = cancelled {
                thread
                    .cancelling
                    .try_update(|cancelling| *cancelling = false);
                tracing::warn!("agent_ui: the turn was not cancelled: {err}");
            }
        });
    }

    // -- the message ---------------------------------------------------------

    /// Installs the text input [`AgentPanelData::submit`] reads from. The
    /// panel view does this with the input it shows.
    pub fn set_input(&self, input: InputHandle) {
        self.inner.borrow_mut().input = Some(input);
        self.follow_input();
    }

    pub(crate) fn set_title_input(&self, input: InputHandle) {
        self.inner.borrow_mut().title_input = Some(input);
    }

    fn input(&self) -> Option<InputHandle> {
        self.inner.borrow().input.clone()
    }

    /// Key handling for Enter in the input. Returns `true` when the key was
    /// consumed: plain Enter submits (and is consumed even when nothing
    /// could be sent); Shift+Enter is left to the input, which inserts a
    /// line break.
    pub fn on_enter(&self, shift: bool) -> bool {
        if self.renaming.get_untracked().is_some() {
            self.end_rename(true);
            return true;
        }
        if shift {
            return false;
        }
        if self.pick_current() || self.accept_other() {
            return true;
        }
        self.submit();
        true
    }

    /// Key handling for Escape in the panel: closes the list, leaves an older message as it is, or
    /// cancels what the agent does.
    /// Returns `true` when it did something.
    pub fn on_escape(&self) -> bool {
        if self.renaming.get_untracked().is_some() {
            self.end_rename(false);
            return true;
        }
        if self.setup.picking.with_untracked(Option::is_some) {
            self.close_picker();
            return true;
        }
        if self.dismiss_suggestions() {
            return true;
        }
        if self.menu_open.get_untracked() {
            self.menu_open.set(false);
            return true;
        }
        if self.end_queued_edit(None) || self.cancel_edit() {
            return true;
        }
        if !Effect::untrack(|| self.thread().is_working()) {
            return false;
        }
        self.cancel();
        true
    }

    /// Key handling for what is written in the input: while the agent asks and no message is
    /// written, a digit picks the option with that number. Returns `true` when it did.
    pub fn on_text(&self, text: &str) -> bool {
        self.close_picker();
        let Some(number) = text.parse::<usize>().ok().filter(|_| text.len() == 1)
        else {
            return false;
        };
        let Some((id, asked)) = Effect::untrack(|| self.thread().first_asked())
        else {
            return false;
        };
        let is_empty = self
            .input()
            .is_some_and(|input| Effect::untrack(|| (input.text)()).is_empty());
        let Some(option) = number.checked_sub(1).filter(|_| is_empty) else {
            return false;
        };
        match asked {
            Asked::Permission(tool) => {
                let option = tool.permission.with_untracked(|permission| {
                    let options = &permission.as_ref()?.options;
                    Some(options.get(option)?.option_id.clone())
                });
                option.is_some_and(|option| self.decide(id, option))
            }
            Asked::Question(question) => {
                let at = question.current.get_untracked();
                let has = question
                    .items
                    .get(at)
                    .is_some_and(|item| option < item.options.len());
                if has {
                    question.pick(option);
                }
                has
            }
        }
    }

    // -- what the agent asks -------------------------------------------------

    /// Answers a permission request with one of its options.
    /// Returns `false` when the request is unknown or already answered.
    pub fn decide(&self, id: u64, option: PermissionOptionId) -> bool {
        let outcome = self
            .all()
            .iter()
            .find_map(|thread| thread.decide(id, &option));
        let Some(outcome) = outcome else {
            return false;
        };
        answer::<Permission>(&*self.backend, id, &outcome);
        true
    }

    /// Takes `text` as the answer to the question that is shown. Without a text the answers are
    /// sent when there are all of them, or the next question is shown. Returns whether the text
    /// was used.
    fn answer_in_words(&self, question: &QuestionData, text: &str) -> bool {
        if text.trim().is_empty() {
            if !question.show_next() {
                self.answer_question(question);
            }
            return false;
        }
        question.pick_other(text);
        true
    }

    /// Sends the answers when every question has one.
    pub(crate) fn answer_question(&self, question: &QuestionData) {
        if !question.is_pending() || !Effect::untrack(|| question.is_complete()) {
            return;
        }
        let answers = question.answers();
        for thread in self.all() {
            thread.answered(question);
        }
        answer::<Question>(
            &*self.backend,
            question.id,
            &QuestionOutcome::Answered { answers },
        );
    }

    /// Answers that the user does not want to answer, which ends the turn.
    pub(crate) fn dismiss_question(&self, id: u64) {
        if self.all().iter().any(|thread| thread.withdraw(id)) {
            let outcome = Cancelled::Cancelled;
            answer::<Question>(
                &*self.backend,
                id,
                &QuestionOutcome::NotAnswered { outcome },
            );
        }
    }

    /// Answers that the user does not decide about the permission `id`, which ends the turn.
    pub(crate) fn dismiss_permission(&self, id: u64) {
        if self.all().iter().any(|thread| thread.withdraw(id)) {
            let outcome = bridge::session::PermissionOutcome::Cancelled;
            answer::<Permission>(&*self.backend, id, &outcome);
        }
    }

    // -- what runs -----------------------------------------------------------

    /// Stops a subagent or a background task of the shown thread; the rest goes on.
    pub(crate) fn stop_task(&self, tool: &ToolCallEntry) {
        let thread = self.thread();
        let Some(id) = thread.id.get_untracked() else {
            return;
        };
        let stop = StopTask {
            thread: id,
            task: tool.task_id().to_string(),
        };
        request(&*self.backend, &stop, move |stopped| {
            if let Err(err) = stopped {
                let notice = format!("It was not stopped: {}", err.message);
                thread.notice.try_update(|told| *told = Some(notice));
            }
        });
    }

    /// Opens or closes the steps of the turn the user looks at, which is the last one at the end
    /// of the transcript.
    pub fn toggle_steps(&self) {
        self.thread().toggle_steps();
    }

    /// Lists what runs in the background, or closes the list.
    pub fn toggle_tasks(&self) {
        self.toggle_bar(Bar::Tasks);
    }

    pub(crate) fn toggle_bar(&self, bar: Bar) {
        self.thread().open_bar.update(|open| {
            *open = (*open != Some(bar)).then_some(bar);
        });
    }

    // -- events --------------------------------------------------------------

    /// Applies what the bridge told or asked. The answers to the panel's requests do not come
    /// this way, see [`ThreadBackend::request`].
    pub fn handle_event(&self, event: Event) {
        let id = match &event {
            Event::Notification(told) => match &**told {
                Notification::AgentUpdate(update) => &update.thread,
                Notification::AgentStatus(status) => &status.thread,
                Notification::AgentOptions(options) => &options.thread,
                Notification::DocsChanged(_)
                | Notification::WorkflowChanged(_)
                | Notification::WorkflowTaskChanged(_)
                | Notification::WorkflowConnection(_) => {
                    return;
                }
            },
            Event::Asked { question, .. } => match question {
                Ask::Permission(permission) => &permission.thread,
                Ask::Question(question) => &question.thread,
            },
            Event::Withdrawn { id } => {
                for thread in self.all() {
                    thread.withdraw(*id);
                }
                return;
            }
            Event::Exited { message } => {
                for thread in self.all() {
                    thread.lost(message);
                }
                self.inner.borrow_mut().asked = AskedOnce::default();
                return self.threads.lost(self.key);
            }
            Event::Response { .. } => return,
        };
        let thread = self.find(id);
        if thread.is_none() && self.stash(&event) {
            return;
        }
        match event {
            Event::Notification(told) => self.told(thread, *told),
            Event::Asked { id, question } => match (thread, question) {
                (Some(thread), Ask::Permission(permission)) => {
                    thread.permission_asked(id, *permission)
                }
                (Some(thread), Ask::Question(question)) => {
                    thread.question_asked(id, question)
                }
                // Nobody will ever answer it: do not leave the agent waiting.
                (None, Ask::Permission(_)) => {
                    let outcome = bridge::session::PermissionOutcome::Cancelled;
                    answer::<Permission>(&*self.backend, id, &outcome);
                }
                (None, Ask::Question(_)) => {
                    let outcome = Cancelled::Cancelled;
                    answer::<Question>(
                        &*self.backend,
                        id,
                        &QuestionOutcome::NotAnswered { outcome },
                    );
                }
            },
            Event::Withdrawn { .. }
            | Event::Exited { .. }
            | Event::Response { .. } => {}
        }
    }

    fn told(&self, thread: Option<ThreadData>, told: Notification) {
        match told {
            Notification::AgentStatus(changed) => {
                let shown =
                    self.shown.get_untracked() && self.thread().is(&changed.thread);
                self.threads.status_changed(&changed, shown, self.key);
                if let Some(thread) = thread {
                    thread.status_changed(changed.status, changed.title);
                }
            }
            Notification::AgentUpdate(update) => {
                if let Some(thread) = thread {
                    thread.update(update.update, update.parent.as_ref());
                }
            }
            Notification::AgentOptions(changed) => {
                if let Some(thread) = thread {
                    self.options_known(&thread, changed.options);
                }
            }
            Notification::DocsChanged(_)
            | Notification::WorkflowChanged(_)
            | Notification::WorkflowTaskChanged(_)
            | Notification::WorkflowConnection(_) => {}
        }
    }

    /// Keeps an event of a thread nobody knows while a new one is being made: it may be of that
    /// one. Returns whether it was kept.
    fn stash(&self, event: &Event) -> bool {
        let mut inner = self.inner.borrow_mut();
        let making = inner.open.iter().any(|thread| {
            thread.phase.get_untracked() == ThreadPhase::Opening
                && thread.id.with_untracked(Option::is_none)
        });
        if !making {
            return false;
        }
        if inner.stash.len() >= MAX_STASHED_EVENTS {
            tracing::warn!("agent_ui: too many events of unknown threads");
            return false;
        }
        inner.stash.push(event.clone());
        true
    }
}
