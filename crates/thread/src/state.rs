//! The threads of the workspace in sight and of the others, and the conversation that is open, which follows
//! Claude: it may say a word every few milliseconds.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use diagnostics::{Call, SLOW, note};
use futures::StreamExt;
use futures::channel::oneshot;
use futures::future::join_all;
use gpui_kit::{AppContext, AsyncApp, Context, EventEmitter, Task, WeakEntity};
use loadable::{Listing, Loadable};
use transcript::Item;
use workspace::{Workspace, WorkspaceId};

use crate::{
    Attention, ChatOption, ClaudeState, Conversations, Decision, Error, News,
    Preset, Profile, ProfileId, SendMode, Thread, ThreadDetail, ThreadId,
    ThreadStatus, attention, begins_anew, home,
};

/// The changes of a conversation are gathered for this long, so a streamed answer is drawn 33 times a second
/// at most, however small its pieces are.
const GATHERING: Duration = Duration::from_millis(30);

/// The pause after a key before the message that is being written is kept.
const DRAFT_DELAY: Duration = Duration::from_millis(500);

/// How many last used threads have a tab. Each one costs time in every frame.
const TABS: usize = 20;

/// What the threads say. That the list or the open thread are others is a `notify`.
#[derive(Clone, Debug)]
pub enum Event {
    /// The list of the workspace in sight was read.
    Listed,
    /// A thread of any workspace has another state, name or time.
    Changed {
        /// That of the thread.
        workspace: WorkspaceId,
        /// As it is now.
        thread: Thread,
        /// Its state before.
        was: ThreadStatus,
    },
    /// Only the items of the open conversation have changed. There is no `notify` with it: the rest of the
    /// window does not depend on them, and need not be drawn again.
    Said,
    /// The user has asked for this new thread.
    Made {
        /// Where it was made, which need not be in sight any more.
        workspace: WorkspaceId,
        /// The new one.
        thread: Thread,
    },
    /// Claude has ended before it took the message, so its text goes back to the user.
    Returned {
        /// The thread it was written in.
        thread: ThreadId,
        /// The message.
        text: String,
    },
    /// Something is missing in a list. It can come with each reading.
    Incomplete {
        /// In which list.
        what: &'static str,
        /// Why.
        error: Error,
    },
    /// Something was not done.
    Failed {
        /// What, in words for the user.
        what: &'static str,
        /// Why.
        error: Error,
    },
}

/// The open conversation and how it is read again while Claude speaks.
#[derive(Default)]
struct Open {
    /// `None` when none is in sight.
    id: Option<ThreadId>,
    /// Of the last one that was open.
    detail: Loadable<ThreadDetail, Error>,
    reading: Option<Task<()>>,
    /// Waiting for the next read.
    ticker: Option<Task<()>>,
    /// It has changed since its last read began.
    is_stale: bool,
}

/// Why the lists of the workspaces out of sight are read.
#[derive(Clone, Copy, PartialEq)]
enum Why {
    /// The user wants to go there.
    Asked,
    /// Nobody has read them yet.
    Unknown,
    /// There are other profiles now.
    Changed,
}

/// A reading of a list that runs.
struct Reading {
    /// Another reading of the same list takes the place of this one.
    number: u64,
    /// What was told since it began. The list need not know of it yet.
    heard: Vec<Thread>,
}

/// The threads of the workspaces, of all profiles. One of the workspaces is in sight.
pub struct Threads {
    conversations: Arc<dyn Conversations>,
    profiles: Loadable<Vec<Profile>, Error>,
    reading_profiles: Option<Task<()>>,
    /// The one in sight.
    workspace: Option<Workspace>,
    /// All of them, as [`Self::know`] was told.
    workspaces: Vec<Workspace>,
    /// The whole list of each repository that was read, by [`Workspace::owner`]. One that has failed waits until
    /// it is asked for.
    repositories: HashMap<WorkspaceId, Loadable<Vec<Thread>, Error>>,
    /// Those lists divided among the workspaces by [`home`], see [`Self::divide`].
    lists: HashMap<WorkspaceId, Loadable<Vec<Thread>, Error>>,
    /// Of the repositories.
    readings: HashMap<WorkspaceId, Reading>,
    last_reading: u64,
    /// Reads the list of the workspace in sight.
    listing: Option<Task<()>>,
    /// Reads the lists of the others that nobody has read yet.
    looking_around: Option<Task<()>>,
    /// Reads the lists of the others for who has asked.
    looking_elsewhere: Option<Task<()>>,
    open: Open,
    /// The last conversation that was open in each workspace out of sight, so that it is here at once after a
    /// return.
    left: HashMap<WorkspaceId, ThreadDetail>,
    /// What the settings say of the profiles and the presets.
    settings: settings::ClaudeSettings,
    /// Those whose Claude starts.
    starting: HashMap<ThreadId, Task<()>>,
    /// The messages that are being written and wait for their pause.
    drafts: HashMap<ThreadId, (String, Task<()>)>,
}

impl EventEmitter<Event> for Threads {}

impl Threads {
    /// Of no workspace yet, see [`Self::show`].
    pub fn new(
        conversations: Arc<dyn Conversations>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut news = conversations.changed();
        cx.spawn(async move |this, cx| {
            while let Some(news) = news.next().await {
                if this.update(cx, |this, cx| this.hear(news, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            conversations,
            profiles: Loadable::Loading,
            reading_profiles: None,
            workspace: None,
            workspaces: Vec::new(),
            repositories: HashMap::new(),
            lists: HashMap::new(),
            readings: HashMap::new(),
            last_reading: 0,
            listing: None,
            looking_around: None,
            looking_elsewhere: None,
            open: Open::default(),
            left: HashMap::new(),
            settings: settings::Settings::default().claude,
            starting: HashMap::new(),
            drafts: HashMap::new(),
        };
        this.read_profiles(cx);
        this
    }

    // What there is

    /// The threads of the workspace, the last used first, the archived ones too.
    #[must_use]
    pub fn list(&self) -> &Loadable<Vec<Thread>, Error> {
        let list = self.workspace.as_ref();
        let list = list.and_then(|it| self.lists.get(&it.id));
        list.unwrap_or(&Loadable::Loading)
    }

    /// What the threads of any workspace want the user to know. `None` also when they were not read yet.
    #[must_use]
    pub fn attention_of(&self, workspace: &WorkspaceId) -> Option<Attention> {
        attention(self.lists.get(workspace)?.items())
    }

    /// The thread with this id, when it is here.
    #[must_use]
    pub fn find(&self, id: &ThreadId) -> Option<&Thread> {
        self.list().items().iter().find(|it| it.id == *id)
    }

    /// Those that a thread can be made under, by the order of the user.
    #[must_use]
    pub fn profiles(&self) -> &Loadable<Vec<Profile>, Error> {
        &self.profiles
    }

    /// What the user calls the profile of the thread, `None` when there is no other one to tell it from.
    #[must_use]
    pub fn profile_of<'a>(&self, thread: &'a Thread) -> Option<&'a str> {
        let profiles = self.profiles.items();
        let is_only = matches!(profiles, [only] if only.id == thread.profile);
        (!profiles.is_empty() && !is_only).then(|| thread.profile.as_str())
    }

    /// The threads of the other workspaces, of those whose list was read. See [`Self::look_elsewhere`].
    #[must_use]
    pub fn elsewhere(&self) -> Vec<(&Workspace, &[Thread])> {
        let others = self.others();
        others
            .filter_map(|it| {
                let threads = self.lists.get(&it.id)?.ready()?;
                Some((it, threads.as_slice()))
            })
            .collect()
    }

    fn others(&self) -> impl Iterator<Item = &Workspace> {
        let shown = self.workspace.as_ref().map(|it| &it.id);
        self.workspaces
            .iter()
            .filter(move |it| shown != Some(&it.id))
    }

    /// The repositories that the workspace in sight is not of.
    fn other_repositories(&self) -> impl Iterator<Item = &Workspace> {
        let shown = self.workspace.as_ref().map(Workspace::owner);
        let mains = self.workspaces.iter().filter(|it| !it.is_worktree());
        mains.filter(move |it| shown != Some(&it.id))
    }

    /// Divides the list of the repository among its workspaces again, after it has changed or after one of its
    /// worktrees was opened or closed.
    fn divide(&mut self, owner: &WorkspaceId) {
        let all = self.repositories.get(owner);
        let of_repository: Vec<_> = self
            .workspaces
            .iter()
            .filter(|it| it.owner() == owner)
            .map(|it| it.id.clone())
            .collect();
        for id in of_repository {
            let list = match all {
                None => None,
                Some(Loadable::Ready(threads)) => {
                    let own = threads
                        .iter()
                        .filter(|it| *home(&it.cwd, owner, &self.workspaces) == id);
                    Some(Loadable::Ready(own.cloned().collect()))
                }
                Some(other) => Some(other.clone()),
            };
            match list {
                Some(list) => self.lists.insert(id, list),
                None => self.lists.remove(&id),
            };
        }
    }

    fn divide_all(&mut self) {
        let workspaces = &self.workspaces;
        self.lists
            .retain(|id, _| workspaces.iter().any(|it| it.id == *id));
        let mains = workspaces.iter().filter(|it| !it.is_worktree());
        for owner in mains.map(|it| it.id.clone()).collect::<Vec<_>>() {
            self.divide(&owner);
        }
    }

    /// The conversation that is open, or was the last time.
    #[must_use]
    pub fn detail(&self) -> &Loadable<ThreadDetail, Error> {
        &self.open.detail
    }

    /// The threads that are offered as tabs, the oldest first: those that are not archived, in the order in
    /// which they were made, so that a message does not move the tab of its thread. A folder can have
    /// hundreds of threads, so there are only the last used ones, the open one, and those that want the user
    /// to know of them.
    #[must_use]
    pub fn tabs(&self) -> Vec<&Thread> {
        let threads = self.list().items().iter();
        let mut tabs: Vec<_> = threads.filter(|it| !it.archived).collect();
        tabs.sort_by_key(|it| Reverse(it.modified));
        let mut index = 0;
        tabs.retain(|it| {
            index += 1;
            index <= TABS
                || it.unread
                || it.status != ThreadStatus::Idle
                || self.open.id.as_ref() == Some(&it.id)
        });
        tabs.sort_by(|a, b| (a.created, &a.id).cmp(&(b.created, &b.id)));
        tabs
    }

    /// How many threads that are not archived have no tab.
    #[must_use]
    pub fn without_tab(&self) -> usize {
        let threads = self.list().items().iter();
        let open = threads.filter(|it| !it.archived).count();
        open - self.tabs().len()
    }

    /// The threads that lose something when their Claude ends now: the answer that is being written, a
    /// command that runs. Those of all worktrees of the repository, `None` asks about all of them.
    #[must_use]
    pub fn busy(&self, repository: Option<&WorkspaceId>) -> Vec<Thread> {
        let busy = self.conversations.busy().into_iter();
        busy.filter(|(of, _)| repository.is_none_or(|it| it == of))
            .map(|(_, thread)| thread)
            .collect()
    }

    /// Asks about the conversations themselves, such as for a patch. That call belongs to a background thread.
    #[must_use]
    pub fn conversations(&self) -> Arc<dyn Conversations> {
        self.conversations.clone()
    }

    // What is in sight

    /// These are all the workspaces now. What was known of one that is gone is forgotten, and the lists of
    /// the new ones are read in the background.
    pub fn know(&mut self, workspaces: Vec<Workspace>, cx: &mut Context<Self>) {
        self.workspaces = workspaces;
        self.divide_all();
        self.look_around(cx);
        // A thread can have moved to another tab.
        cx.emit(Event::Listed);
        cx.notify();
    }

    /// The window shows another workspace now, `None` is none. What is known of its threads is here at once,
    /// and they are read again. The conversation that was open there last is here too, until [`Self::open`]
    /// reads it again or opens another.
    pub fn show(&mut self, workspace: Option<Workspace>, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.workspace, workspace);
        let detail = std::mem::take(&mut self.open.detail);
        if let (Some(before), Loadable::Ready(detail)) = (before, detail) {
            self.left.insert(before.id, detail);
        }
        // One that was opened just now.
        if let Some(shown) = &self.workspace
            && self.workspaces.iter().all(|it| it.id != shown.id)
        {
            let owner = shown.owner().clone();
            self.workspaces.push(shown.clone());
            self.divide(&owner);
        }
        self.begin_anew(cx);
        let workspace = self.workspace.as_ref();
        if let Some(detail) = workspace.and_then(|it| self.left.remove(&it.id)) {
            self.open.detail = Loadable::Ready(detail);
        }
    }

    fn begin_anew(&mut self, cx: &mut Context<Self>) {
        self.listing = None;
        self.open(None, cx);
        self.open = Open::default();
        self.read_list(cx);
        self.look_around(cx);
        cx.notify();
    }

    /// Opens the thread, as it is: its Claude does not start by that. `None` when nobody looks at any. Then the
    /// list still watches the state of the last one.
    pub fn open(&mut self, thread: Option<ThreadId>, cx: &mut Context<Self>) {
        if thread.is_none() && self.open.id.is_none() {
            return;
        }
        // The conversations mark it as read too, this is only sooner.
        if let Some(workspace) = &self.workspace {
            let whole = self.repositories.get_mut(workspace.owner());
            let own = self.lists.get_mut(&workspace.id);
            for list in [whole, own].into_iter().flatten() {
                if let Loadable::Ready(threads) = list
                    && let Some(id) = &thread
                    && let Some(listed) = threads.iter_mut().find(|it| it.id == *id)
                {
                    listed.unread = false;
                }
            }
        }
        self.conversations.watch(thread.as_ref());
        self.open.id = thread;
        self.open.ticker = None;
        self.open.reading = None;
        self.read_open(cx);
        cx.notify();
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Changed(thread) => {
                if self.open.id.as_ref() == Some(&thread) {
                    self.open.is_stale = true;
                    if self.open.ticker.is_none() {
                        self.follow(cx);
                    }
                }
            }
            News::Listed {
                workspace,
                thread,
                was,
            } => {
                if self.put(&workspace, &thread) {
                    cx.notify();
                }
                let workspace =
                    home(&thread.cwd, &workspace, &self.workspaces).clone();
                cx.emit(Event::Changed {
                    workspace,
                    thread,
                    was,
                });
            }
            News::Returned { thread, text } => {
                cx.emit(Event::Returned { thread, text });
            }
        }
    }

    /// Puts the thread into the list of the repository, in place of what was known of it. A list that was not
    /// read stays so, as one with a single thread would pass for a whole one. Says whether a list has changed.
    fn put(&mut self, owner: &WorkspaceId, thread: &Thread) -> bool {
        if let Some(reading) = self.readings.get_mut(owner) {
            reading.heard.retain(|it| it.id != thread.id);
            reading.heard.push(thread.clone());
        }
        let Some(Loadable::Ready(threads)) = self.repositories.get_mut(owner) else {
            return false;
        };
        match threads.iter_mut().find(|it| it.id == thread.id) {
            Some(listed) if listed == thread => return false,
            Some(listed) => *listed = thread.clone(),
            None => threads.push(thread.clone()),
        }
        threads.sort_by_key(|it| Reverse(it.modified));
        self.divide(owner);
        true
    }

    // Reading

    /// Calls the conversations in the background and writes it down. `is_quiet` leaves the success out.
    fn ask<T: Send + 'static>(
        &self,
        is_quiet: bool,
        operation: &'static str,
        params: String,
        cx: &Context<Self>,
        call: impl FnOnce(&dyn Conversations) -> Result<T, Error> + Send + 'static,
    ) -> Task<Result<T, Error>> {
        let conversations = self.conversations.clone();
        cx.background_spawn(async move {
            Call {
                is_quiet,
                ..Call::new("thread", operation, &params)
            }
            .observe(|| call(conversations.as_ref()))
        })
    }

    fn read_profiles(&mut self, cx: &mut Context<Self>) {
        if self.profiles.error().is_some() {
            self.profiles = Loadable::Loading;
        }
        let reading =
            self.ask(false, "profiles", String::new(), cx, |it| it.profiles());
        self.reading_profiles = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            update(&this, cx, |this, cx| {
                if let Err(error) = &read {
                    let (what, error) = ("Cannot load: profiles", error.clone());
                    cx.emit(Event::Failed { what, error });
                }
                this.profiles = read.into();
                cx.notify();
            });
        }));
    }

    /// A reading of the list begins now, in place of one that runs. Returns its number.
    fn begin_reading(&mut self, owner: &WorkspaceId) -> u64 {
        self.last_reading += 1;
        let (number, heard) = (self.last_reading, Vec::new());
        self.readings
            .insert(owner.clone(), Reading { number, heard });
        number
    }

    /// Takes the list that the reading has brought and returns its problems. What was told while it ran goes
    /// over it, as the list can be older. When the list is the newer one, more news are on the way. `None`
    /// when another reading has taken the place of this one.
    fn end_reading(
        &mut self,
        owner: &WorkspaceId,
        number: u64,
        read: Result<Listing<Thread, Error>, Error>,
    ) -> Option<Result<Vec<Error>, Error>> {
        let is_last =
            (self.readings.get(owner)).is_some_and(|it| it.number == number);
        if !is_last {
            return None;
        }
        let reading = self.readings.remove(owner)?;
        Some(read.map(|Listing { items, problems }| {
            self.repositories
                .insert(owner.clone(), Loadable::Ready(items));
            self.divide(owner);
            for thread in &reading.heard {
                self.put(owner, thread);
            }
            problems
        }))
    }

    /// Reads the list again. The old one stays in sight meanwhile, unless it has failed.
    pub fn read_list(&mut self, cx: &mut Context<Self>) {
        let Some(workspace) = &self.workspace else {
            return;
        };
        let owner = workspace.owner().clone();
        if self.list().error().is_some() {
            self.repositories.remove(&owner);
            self.divide(&owner);
        }
        let number = self.begin_reading(&owner);
        let (params, asked) = (owner.to_string(), owner.clone());
        let reading =
            self.ask(false, "threads", params, cx, move |it| it.threads(&asked));
        self.listing = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            update(&this, cx, |this, cx| {
                let Some(read) = this.end_reading(&owner, number, read) else {
                    return;
                };
                match read {
                    Ok(problems) => tell_problems(problems, cx),
                    Err(error) => {
                        let (what, told) = ("Cannot load: threads", error.clone());
                        cx.emit(Event::Failed { what, error: told });
                        this.repositories
                            .insert(owner.clone(), Loadable::Failed(error));
                        this.divide(&owner);
                    }
                }
                cx.emit(Event::Listed);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Reads the threads of the other workspaces again, for who wants to go there.
    pub fn look_elsewhere(&mut self, cx: &mut Context<Self>) {
        let others = self.other_repositories();
        let others = others.map(|it| it.id.clone()).collect();
        self.looking_elsewhere = Some(Self::read_others(others, Why::Asked, cx));
    }

    /// Forgets the lists of repositories that are gone, and reads those of the others that nobody has read yet.
    /// Without the folder there is nothing to read them from.
    fn look_around(&mut self, cx: &mut Context<Self>) {
        let (shown, workspaces) = (self.workspace.as_ref(), &self.workspaces);
        let is_here = |id: &WorkspaceId| {
            let mut all = shown.into_iter().chain(workspaces);
            all.any(|it| it.id == *id || it.owner() == id)
        };
        self.repositories.retain(|id, _| is_here(id));
        self.readings.retain(|id, _| is_here(id));
        self.left.retain(|id, _| is_here(id));
        let unknown = self
            .other_repositories()
            .filter(|it| !it.missing && !self.repositories.contains_key(&it.id));
        let unknown = unknown.map(|it| it.id.clone()).collect();
        self.looking_around = Some(Self::read_others(unknown, Why::Unknown, cx));
    }

    /// Reads the lists one after another. Of a failure the user gets to know only when they have asked.
    fn read_others(
        repositories: Vec<WorkspaceId>,
        why: Why,
        cx: &Context<Self>,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            for owner in repositories {
                let mut begun = None;
                update(&this, cx, |this, cx| {
                    let shown = this.workspace.as_ref().map(Workspace::owner);
                    // Another reading can have brought it meanwhile.
                    if shown == Some(&owner)
                        || why == Why::Unknown
                            && this.repositories.contains_key(&owner)
                    {
                        return;
                    }
                    let (params, asked) = (owner.to_string(), owner.clone());
                    let number = this.begin_reading(&owner);
                    // A failure is a part of the answer, as it is not always a problem.
                    let reading = this.ask(
                        false,
                        "threads_elsewhere",
                        params,
                        cx,
                        move |it| Ok(it.threads(&asked)),
                    );
                    begun = Some((number, reading));
                });
                let Some((number, reading)) = begun else {
                    continue;
                };
                let Ok(read) = reading.await else { continue };
                update(&this, cx, |this, cx| {
                    this.take_other(&owner, number, read, why == Why::Asked, cx);
                });
            }
        })
    }

    /// Takes what a reading of [`Self::read_others`] has brought.
    fn take_other(
        &mut self,
        owner: &WorkspaceId,
        number: u64,
        read: Result<Listing<Thread, Error>, Error>,
        is_asked: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(read) = self.end_reading(owner, number, read) else {
            return;
        };
        let problems = read.unwrap_or_else(|error| {
            // What was known of it is of more use than the failure.
            let list = self.repositories.entry(owner.clone());
            list.or_insert_with(|| Loadable::Failed(error.clone()));
            self.divide(owner);
            vec![error]
        });
        if is_asked {
            tell_problems(problems, cx);
        } else {
            for error in problems {
                // Who goes to the workspace is told.
                tracing::info!(
                    workspace = owner.as_str(),
                    error = &error as &dyn std::error::Error,
                    "the threads of a workspace out of sight are not known"
                );
            }
        }
        cx.notify();
    }

    /// Reads the open conversation. What is already here of it stays in sight meanwhile.
    fn read_open(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.open.id.clone() else {
            return;
        };
        let known = self.open.detail.ready();
        if known.is_none_or(|detail| detail.thread.id != id) {
            self.open.detail = Loadable::Loading;
        }
        // This read is newer than the one that waits, which could otherwise end after it, and than what was
        // told till now.
        self.open.ticker = None;
        self.open.is_stale = false;
        let reading =
            self.ask(false, "thread", id.to_string(), cx, move |it| it.read(&id));
        self.open.reading = Some(cx.spawn(async move |this, cx| {
            let read = reading.await;
            update(&this, cx, |this, cx| this.set_detail(read, cx));
        }));
        cx.notify();
    }

    /// Reads the conversation once more after the pause. What changes meanwhile waits for the next read, one
    /// that runs is not cut off by it.
    fn follow(&mut self, cx: &mut Context<Self>) {
        self.open.ticker = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(GATHERING).await;
            let mut reading = None;
            update(&this, cx, |this, cx| {
                this.open.is_stale = false;
                // This read is newer than the one that runs.
                this.open.reading = None;
                reading = this.open.id.clone().map(|id| {
                    this.ask(true, "thread", id.to_string(), cx, move |it| {
                        it.read(&id)
                    })
                });
            });
            let Some(reading) = reading else { return };
            let read = reading.await;
            update(&this, cx, |this, cx| this.refresh(read, cx));
        }));
    }

    /// Tells only about what has changed.
    fn refresh(
        &mut self,
        read: Result<ThreadDetail, Error>,
        cx: &mut Context<Self>,
    ) {
        match (&mut self.open.detail, read) {
            (Loadable::Ready(old), Ok(new))
                if old.thread == new.thread && old.chat == new.chat =>
            {
                if !are_same(&old.items, &new.items) {
                    old.items = new.items;
                    cx.emit(Event::Said);
                }
                self.follow_on(cx);
            }
            (_, read) => self.set_detail(read, cx),
        }
    }

    fn set_detail(
        &mut self,
        read: Result<ThreadDetail, Error>,
        cx: &mut Context<Self>,
    ) {
        match &read {
            Ok(detail) => {
                // What was told since the read began is in the list already, and can be newer than this.
                if !self.open.is_stale
                    && let Some(workspace) = self.workspace.clone()
                {
                    self.put(workspace.owner(), &detail.thread);
                }
            }
            Err(error) => {
                let (what, error) = ("Cannot load: thread", error.clone());
                cx.emit(Event::Failed { what, error });
            }
        }
        self.open.detail = read.into();
        self.follow_on(cx);
        cx.notify();
    }

    /// What has changed during the read is read once more.
    fn follow_on(&mut self, cx: &mut Context<Self>) {
        self.open.ticker = None;
        if self.open.is_stale {
            self.follow(cx);
        }
    }

    /// Reads again what could not be read.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        note("retry", "threads");
        if self.profiles.error().is_some() {
            self.read_profiles(cx);
        }
        if self.list().error().is_some() {
            self.read_list(cx);
        }
        if self.open.detail.error().is_some() {
            self.read_open(cx);
        }
    }

    // Threads

    /// What each thread that is made from now on starts with. With other profiles the lists are read again, those
    /// that are in sight stay meanwhile.
    pub fn set_settings(
        &mut self,
        settings: &settings::ClaudeSettings,
        cx: &mut Context<Self>,
    ) {
        let before = std::mem::replace(&mut self.settings, settings.clone());
        if before.profiles != self.settings.profiles {
            self.read_profiles(cx);
            self.read_list(cx);
            let others = self.other_repositories().filter(|it| !it.missing);
            let others = others.map(|it| it.id.clone()).collect();
            self.looking_around = Some(Self::read_others(others, Why::Changed, cx));
        }
    }

    /// Makes a thread in the folder of the workspace, under the first profile when it is not said under which. It
    /// is told of by [`Event::Made`].
    pub fn add(&mut self, profile: Option<&ProfileId>, cx: &mut Context<Self>) {
        note("create thread", "");
        let made = self.place(profile).map(|(workspace, profile)| {
            let preset = self.settings.preset_of_new_in(profile.as_str()).cloned();
            // Its text is private, the log has only the name.
            let name = preset.as_ref().map(|it| format!(", preset {}", it.name));
            let params = format!(
                "{workspace}, profile {profile}{}",
                name.unwrap_or_default()
            );
            let call = move |it: &dyn Conversations| {
                it.add(&workspace, &profile, preset.as_ref())
            };
            (params, call)
        });
        self.make("The thread was not created", "create_thread", made, cx);
    }

    /// Where a new thread belongs. A profile that is gone gives way to the first one.
    fn place(
        &self,
        profile: Option<&ProfileId>,
    ) -> Option<(WorkspaceId, ProfileId)> {
        let mut profiles = self.profiles.items().iter().map(|it| &it.id);
        let first = profiles.clone().next()?;
        let wanted = profiles.find(|it| Some(*it) == profile);
        let profile = wanted.unwrap_or(first).clone();
        Some((self.workspace.as_ref()?.id.clone(), profile))
    }

    fn make(
        &mut self,
        what: &'static str,
        operation: &'static str,
        made: Option<(
            String,
            impl FnOnce(&dyn Conversations) -> Result<Thread, Error> + Send + 'static,
        )>,
        cx: &mut Context<Self>,
    ) {
        let (Some((params, call)), Some(workspace)) = (made, self.workspace.clone())
        else {
            let error = Error::NothingSelected;
            cx.emit(Event::Failed { what, error });
            return;
        };
        let done = move |this: &mut Self, thread: Thread, cx: &mut Context<Self>| {
            // A reading that runs need not know of it, and who opens it would leave it as one that is gone.
            this.put(workspace.owner(), &thread);
            let workspace = workspace.id;
            cx.emit(Event::Made { workspace, thread });
        };
        self.change(what, operation, params, call, done, cx)
            .detach();
    }

    /// Gives the thread another title.
    pub fn retitle(
        &mut self,
        thread: ThreadId,
        title: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), Error>> {
        note("rename thread", &thread);
        self.change(
            "The thread was not renamed",
            "rename_thread",
            thread.to_string(),
            move |it| it.retitle(&thread, &title),
            |_, (), _| {},
            cx,
        )
    }

    /// Hides the thread from the list, or takes it back.
    pub fn put_away(
        &mut self,
        thread: ThreadId,
        is_archived: bool,
        cx: &mut Context<Self>,
    ) {
        let params = format!("{thread}, {is_archived}");
        note("archive thread", &params);
        self.change(
            "The thread was not changed",
            "set_thread_archived",
            params,
            move |it| it.put_away(&thread, is_archived),
            |this, (), cx| this.read_list(cx),
            cx,
        )
        .detach();
    }

    /// Starts Claude for the thread, so that the first message need not wait for it. When it fails,
    /// [`Chat::claude`](crate::Chat::claude) says why.
    pub fn start(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        // Also each letter of a message asks for it.
        if self.starting.contains_key(&thread) {
            return;
        }
        note("start thread", &thread);
        let started = thread.clone();
        let params = thread.to_string();
        let starting = self.ask(false, "start_thread", params, cx, move |it| {
            it.start(&started)
        });
        let started = thread.clone();
        let task = cx.spawn(async move |this, cx| {
            // A failure was written down, and the thread itself has it.
            let is_ok = starting.await.is_ok();
            tracing::debug!(thread = started.as_str(), is_ok, "the start has ended");
            update(&this, cx, |this, _| {
                this.starting.remove(&started);
            });
        });
        self.starting.insert(thread, task);
    }

    // The conversation

    /// Changes the conversation and reads it again, so the change is seen at once.
    fn change_open<T: Clone + Send + 'static>(
        &mut self,
        what: &'static str,
        operation: &'static str,
        params: String,
        call: impl FnOnce(&dyn Conversations) -> Result<T, Error> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<T, Error>> {
        let done = |this: &mut Self, _: T, cx: &mut Context<Self>| {
            this.read_open(cx);
        };
        self.change(what, operation, params, call, done, cx)
    }

    /// Sends a message. Its text is private, so the log has only its length. A command that begins another
    /// conversation, such as `/clear`, makes a new thread, and this one stays as it is.
    pub fn send(
        &mut self,
        thread: ThreadId,
        text: String,
        mode: SendMode,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), Error>> {
        let size = text.len();
        note("send message", format!("{thread}, {mode:?}, {size} bytes"));
        if begins_anew(&text) {
            let detail = self.open.detail.ready();
            let same = detail.filter(|it| it.thread.id == thread);
            let profile = same.map(|it| it.thread.profile.clone());
            self.keep_draft(thread, String::new(), cx);
            self.add(profile.as_ref(), cx);
            return Task::ready(Ok(()));
        }
        // What was kept of it is no longer a draft.
        self.drafts.remove(&thread);
        self.change_open(
            "The message was not sent",
            "send_message",
            thread.to_string(),
            move |it| it.send(&thread, &text, mode),
            cx,
        )
    }

    /// Stops the answer.
    pub fn stop(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        note("stop thread", &thread);
        self.change_open(
            "The thread was not stopped",
            "stop_thread",
            thread.to_string(),
            move |it| it.stop(&thread),
            cx,
        )
        .detach();
    }

    /// Answers what Claude asks. Both are private, the log has only the kind of the answer.
    pub fn answer(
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
        let params = format!("{thread}, {kind}");
        note("answer Claude", &params);
        self.change_open(
            "The answer was not sent",
            "answer_request",
            params,
            move |it| it.answer(&thread, &request, &decision),
            cx,
        )
        .detach();
    }

    /// Changes how Claude works in the thread.
    pub fn choose(
        &mut self,
        thread: ThreadId,
        option: ChatOption,
        cx: &mut Context<Self>,
    ) {
        let params = format!("{thread}, {option:?}");
        note("change options", &params);
        self.change_open(
            "The choice does not hold",
            "set_chat_option",
            params,
            move |it| it.choose(&thread, &option),
            cx,
        )
        .detach();
    }

    /// Chooses all that the preset names. Its text is private, the log has only the name.
    pub fn apply(
        &mut self,
        thread: ThreadId,
        preset: Preset,
        cx: &mut Context<Self>,
    ) {
        let params = format!("{thread}, {}", preset.name);
        note("apply preset", &params);
        self.change_open(
            "The preset does not hold",
            "apply_preset",
            params,
            move |it| it.apply(&thread, &preset),
            cx,
        )
        .detach();
    }

    /// Takes a message out of the queue and returns its text, so that it can be edited.
    pub fn take_queued(
        &mut self,
        thread: ThreadId,
        message: u64,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, Error>> {
        let params = format!("{thread}, {message}");
        note("take queued message", &params);
        self.change_open(
            "The message was not taken back",
            "take_queued",
            params,
            move |it| it.take_queued(&thread, message),
            cx,
        )
    }

    /// Takes all messages out of the queue.
    pub fn clear_queue(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        note("clear queue", &thread);
        self.change_open(
            "The messages were not taken back",
            "clear_queue",
            thread.to_string(),
            move |it| it.clear_queue(&thread),
            cx,
        )
        .detach();
    }

    /// Moves a message of the queue before the one that is ahead of it.
    pub fn raise_queued(
        &mut self,
        thread: ThreadId,
        message: u64,
        cx: &mut Context<Self>,
    ) {
        let params = format!("{thread}, {message}");
        note("raise queued message", &params);
        self.change_open(
            "The message was not moved",
            "raise_queued",
            params,
            move |it| it.raise_queued(&thread, message),
            cx,
        )
        .detach();
    }

    /// Sends a message of the queue now, an answer that is being written takes it in.
    pub fn send_queued(
        &mut self,
        thread: ThreadId,
        message: u64,
        cx: &mut Context<Self>,
    ) {
        let params = format!("{thread}, {message}");
        note("send queued message", &params);
        self.change_open(
            "The message was not sent",
            "send_queued",
            params,
            move |it| it.send_queued(&thread, message),
            cx,
        )
        .detach();
    }

    // Drafts

    /// Keeps the message that is being written, after a pause. The first letter starts Claude when it does not
    /// run.
    pub fn keep_draft(
        &mut self,
        thread: ThreadId,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let detail = self.open.detail.ready();
        let detail = detail.filter(|it| it.thread.id == thread);
        let chat = detail.and_then(|it| it.chat.as_ref());
        let is_off = chat.is_some_and(|it| it.claude == ClaudeState::Off);
        if is_off && !text.trim().is_empty() {
            self.start(thread.clone(), cx);
        }
        let waiting = thread.clone();
        let pause = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DRAFT_DELAY).await;
            update(&this, cx, |this, cx| this.save_draft(&waiting, cx).detach());
        });
        self.drafts.insert(thread, (text, pause));
    }

    fn save_draft(&mut self, thread: &ThreadId, cx: &Context<Self>) -> Task<()> {
        let Some((text, _)) = self.drafts.remove(thread) else {
            return Task::ready(());
        };
        let id = thread.clone();
        let saving = self.ask(true, "set_draft", id.to_string(), cx, move |it| {
            it.keep_draft(&id, &text)
        });
        cx.background_spawn(async move {
            // A failure was written down. The text is still in the field.
            if saving.await.is_ok() {
                tracing::trace!("the draft is saved");
            }
        })
    }

    /// Saves at once all that waits for its pause, for the end of the application.
    pub fn save_drafts(&mut self, cx: &Context<Self>) -> Task<()> {
        let waiting: Vec<_> = self.drafts.keys().cloned().collect();
        let saves: Vec<_> =
            waiting.iter().map(|it| self.save_draft(it, cx)).collect();
        cx.background_spawn(async move {
            join_all(saves).await;
        })
    }

    // Changes

    /// Makes a change that nothing cancels, and tells of a failure.
    fn change<T: Clone + Send + 'static>(
        &mut self,
        what: &'static str,
        operation: &'static str,
        params: String,
        call: impl FnOnce(&dyn Conversations) -> Result<T, Error> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<T, Error>> {
        let conversations = self.conversations.clone();
        let changing = cx.background_spawn(async move {
            Call {
                limit: SLOW,
                ..Call::new("thread", operation, &params)
            }
            .observe(|| call(conversations.as_ref()))
        });
        let (sender, receiver) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = changing.await;
            update(&this, cx, |this, cx| {
                match result.clone() {
                    Ok(value) => done(this, value, cx),
                    Err(error) => cx.emit(Event::Failed { what, error }),
                }
                cx.notify();
            });
            // Who does not wait for the result has dropped the receiver. That is no error.
            if sender.send(result).is_err() {
                tracing::trace!("nobody waits for the result of {operation}");
            }
        })
        .detach();
        cx.background_spawn(async move {
            receiver.await.unwrap_or(Err(Error::Interrupted))
        })
    }
}

/// Changes the state from a background task, unless the window was closed meanwhile.
fn update(
    this: &WeakEntity<Threads>,
    cx: &mut AsyncApp,
    change: impl FnOnce(&mut Threads, &mut Context<Threads>),
) {
    if this.update(cx, change).is_err() {
        tracing::debug!("the result came after the window was closed");
    }
}

fn tell_problems(problems: Vec<Error>, cx: &mut Context<Threads>) {
    for error in problems {
        cx.emit(Event::Incomplete {
            what: "threads",
            error,
        });
    }
}

/// Most of the items are the same ones, so their texts are not compared.
fn are_same(old: &[Arc<Item>], new: &[Arc<Item>]) -> bool {
    let is_same =
        |(old, new): (&Arc<Item>, &Arc<Item>)| Arc::ptr_eq(old, new) || old == new;
    old.len() == new.len() && old.iter().zip(new).all(is_same)
}
