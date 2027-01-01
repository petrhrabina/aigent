//! The conversations of the Claude Code of the person.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::{self, ScopedJoinHandle};
use std::time::{Duration, SystemTime};

use claude_agent::{Claude, Page};
use db::Database;
use futures::channel::mpsc::UnboundedReceiver;
use futures::future::join_all;
use git::Patch;
use loadable::Listing;
use page::LocalPages;
use process::Environment;
use serde_json::json;
use transcript::FileEdit;
use uuid::Uuid;
use workspace::WorkspaceId;
use worktree::repository;

use crate::accounts::{Account, Known, profile_over};
use crate::choices::sdk_mode;
use crate::claude::within;
use crate::presets::choices_of;
use crate::shared::{
    CALL, OnDisk, READING, Shared, account_of, changed, gone_or, not_changed,
    offered, option_name, store_title,
};
use crate::table::Meta;
use crate::talk::{NEW_THREAD, Talk};
use crate::{
    ChatOption, ChatOptions, ClaudeSettings, Conversations, Decision, Error, News,
    Preset, Profile, ProfileId, SendMode, Thread, ThreadDetail, ThreadId,
    begins_anew, checked_title,
};

/// How long Claude may take to stop. Then it is closed, a stop has to work always.
const STOPPING: Duration = Duration::from_secs(5);

/// What the conversations are over.
pub struct Setup {
    /// Which Claude Code to use and how.
    pub settings: ClaudeSettings,
    /// Where the user can have chosen another program.
    pub chosen: Option<Arc<dyn settings::Files>>,
    /// For Claude Code.
    pub environment: Environment,
    /// Where it is kept what Claude Code does not know.
    pub database: Database,
    /// The folders that a thread can be in.
    pub worktrees: worktree::LocalStore,
    /// Those that Claude can read. `None` gives it no tools for them.
    pub pages: Option<Arc<LocalPages>>,
}

/// Conversations of Claude Code on this computer. One Claude serves all those of one folder of Claude Code. It
/// starts with the first use, and ends with this.
pub struct LocalConversations {
    shared: Arc<Shared>,
    workspaces: workspace::LocalStore,
}

impl LocalConversations {
    /// Starts nothing of Claude yet.
    ///
    /// # Errors
    ///
    /// Fails when the system does not give a thread that closes idle sessions.
    pub fn open(setup: Setup) -> Result<Self, Error> {
        let workspaces = workspace::LocalStore::new(setup.database.clone());
        Ok(Self {
            shared: Shared::start(setup)?,
            workspaces,
        })
    }

    /// Gives the Claude of the first profile to who is no thread. That call waits for its start.
    pub fn claude(
        &self,
    ) -> impl Fn() -> Result<Claude, Error> + Send + Sync + use<> {
        let shared = self.shared.clone();
        move || {
            let claude = shared.accounts.first().claude();
            claude.map_err(|it| it.told("Claude cannot be asked"))
        }
    }

    /// The threads of the repository over the main folder `cwd`, also those of the other worktrees of its
    /// repository, and of those that are gone, the last used first.
    fn list(
        &self,
        workspace: &WorkspaceId,
        cwd: &Path,
    ) -> Result<Listing<Thread, Error>, Error> {
        let known = self.shared.worktrees.folders(cwd)?;
        // Claude Code itself looks only to the worktrees that git has now.
        let now = repository::list(cwd).unwrap_or_else(|error| {
            tracing::debug!("the worktrees are not known: {error}");
            Vec::new()
        });
        let is_now =
            |cwd: &Path| now.iter().any(|it| !it.is_missing && it.path == cwd);
        let gone = known.iter().filter(|it| !is_now(&it.cwd));
        let mut folders = vec![cwd.to_path_buf()];
        folders.extend(gone.map(|it| it.cwd.clone()));
        let metas = self.shared.table.metas()?;
        let is_here = |it: &Meta| {
            it.cwd == cwd
                || it.workspace.as_ref() == Some(workspace)
                || known.iter().any(|folder| folder.cwd == it.cwd)
        };
        let profiles = self.shared.accounts.known();
        let accounts = self.accounts_of(
            workspace,
            &profiles,
            metas.iter().filter(|it| is_here(it)),
        );
        let (on_disk, problems) = read_all(&accounts, &folders, &profiles)?;
        let shared = &self.shared;
        shared.take_over(workspace, cwd, &on_disk, metas, is_here, &profiles);
        shared.keep_folders(workspace, cwd, &known, &now);
        let talks = shared.talks_of(workspace);
        let mut threads: Vec<_> = talks
            .iter()
            .map(|it| it.state.lock().thread.clone())
            .collect();
        threads.sort_by_key(|it| Reverse(it.modified));
        // That of an account without a profile was needed only for this.
        shared.wake_keeper();
        Ok(Listing {
            items: threads,
            problems,
        })
    }

    /// Where the threads of the repository can be: the accounts of the profiles, and those without one that some
    /// thread is known to be of.
    fn accounts_of<'a>(
        &self,
        workspace: &WorkspaceId,
        profiles: &[Known],
        metas: impl Iterator<Item = &'a Meta>,
    ) -> Vec<Arc<Account>> {
        let of_profiles = profiles.iter().map(|it| it.folder.clone());
        let talks = self.shared.talks_of(workspace);
        let of_talks = talks.iter().map(|it| account_of(it).folder.clone());
        let of_metas = metas.filter_map(|it| it.config_dir.clone());
        let mut folders: Vec<_> = of_profiles.collect();
        for folder in of_talks.chain(of_metas) {
            if !folders.contains(&folder) && folder.is_dir() {
                folders.push(folder);
            }
        }
        let accounts = folders.iter().map(|it| self.shared.accounts.over(it));
        let mut accounts: Vec<Arc<Account>> = accounts.collect();
        // More profiles can be over one.
        let mut seen = HashSet::new();
        accounts.retain(|it| seen.insert(it.folder.clone()));
        accounts
    }

    /// A new thread in the folder. One that nobody has written anything to is given again, so that they
    /// do not pile up. It starts anew when the preset is another one than when it was made.
    fn make(
        &self,
        workspace: &WorkspaceId,
        cwd: &Path,
        profile: &ProfileId,
        preset: Option<&Preset>,
    ) -> Result<Thread, Error> {
        let account = self.shared.accounts.of(profile)?;
        let options = options_of_new(&account, preset)?;
        for talk in self.shared.talks_of(workspace) {
            let (is_free, is_same) = {
                let state = talk.state.lock();
                let is_free = state.is_blank()
                    && !state.thread.archived
                    && state.thread.profile == *profile
                    && state.account.folder == account.folder
                    && state.thread.cwd == cwd;
                (is_free, state.made_with.as_ref() == preset)
            };
            if !is_free {
                continue;
            }
            if !is_same {
                // One that is just starting was told of the options before.
                let _opening = talk.opening.lock();
                let session = self.shared.change(&talk, |state| {
                    // The user can have written to it meanwhile.
                    state.is_blank().then(|| {
                        state.options = options.clone();
                        state.made_with = preset.cloned();
                        state.put_away()
                    })
                });
                if session.is_none() {
                    continue;
                }
            }
            let thread = talk.state.lock().thread.clone();
            return Ok(thread);
        }
        let now = SystemTime::now();
        // Claude Code takes the id over, so the thread keeps it for ever.
        let id = ThreadId::new(Uuid::new_v4().to_string());
        let thread = Thread {
            title: NEW_THREAD.to_string(),
            created: now,
            modified: now,
            ..Shared::blank(id, cwd, profile.clone())
        };
        let talk = self.shared.add(workspace, thread.clone(), account, true);
        let mut state = talk.state.lock();
        state.made_under = Some(profile.clone());
        state.options = options;
        state.made_with = preset.cloned();
        Ok(thread)
    }

    /// Chooses one thing. [`Talk::opening`] has to be held: a Claude that is just starting was told of the
    /// options before. `is_checked` refuses what a running Claude has not offered.
    fn choose_now(
        &self,
        talk: &Talk,
        option: &ChatOption,
        is_checked: bool,
    ) -> Result<(), Error> {
        let account = account_of(talk);
        let models = account.choices().models;
        let (session, before) = {
            let state = talk.state.lock();
            (state.session.clone(), state.options.clone())
        };
        let options = changed(before.clone(), option, &models)?;
        if let Some(session) = session {
            if is_checked {
                offered(&options, option, &models)?;
            }
            let (told, wanted) = (options.clone(), option.clone());
            let has_effort = before.effort == options.effort;
            let done = within(CALL, async move {
                match wanted {
                    ChatOption::Mode(mode) => {
                        return session.set_permission_mode(sdk_mode(mode)).await;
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
            .change(talk, |state| state.choose(options.clone(), is_mode));
        if !is_mode {
            account.know(|known| {
                (known.model, known.effort) = (options.model, options.effort);
            });
        }
        Ok(())
    }
}

/// What the preset does not name is as without it. What Claude does not offer is told when it starts.
fn options_of_new(
    account: &Account,
    preset: Option<&Preset>,
) -> Result<ChatOptions, Error> {
    let choices = account.choices();
    let mut options = choices.for_new();
    let Some(preset) = preset else {
        return Ok(options);
    };
    for option in choices_of(preset) {
        options = changed(options, &option, &choices.models)?;
    }
    options.system.clone_from(&preset.system);
    Ok(options)
}

/// Reads the conversations of these folders from all the accounts at once. It fails only when none of them can be
/// read.
fn read_all(
    accounts: &[Arc<Account>],
    folders: &[PathBuf],
    profiles: &[Known],
) -> Result<(OnDisk, Vec<Error>), Error> {
    let stored = |account: &Account| {
        account.call(READING, |claude| {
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
        })
    };
    let read: Vec<_> = match accounts {
        [account] => vec![stored(account)],
        accounts => thread::scope(|scope| {
            let stored = &stored;
            let readings: Vec<_> = accounts
                .iter()
                .map(|account| scope.spawn(move || stored(account)))
                .collect();
            let read = readings.into_iter().map(ScopedJoinHandle::join);
            read.map(|it| it.unwrap_or_else(|panic| resume_unwind(panic)))
                .collect()
        }),
    };
    let (mut on_disk, mut problems) = (OnDisk::default(), Vec::new());
    for (account, stored) in accounts.iter().zip(read) {
        match stored {
            Ok(stored) => {
                on_disk.read.insert(account.folder.clone());
                for conversation in stored {
                    let copies = on_disk
                        .conversations
                        .entry(conversation.session_id.clone())
                        .or_default();
                    copies.push((account.clone(), conversation));
                }
            }
            Err(fault) => {
                let profile = profile_over(profiles, None, &account.folder);
                let what = if accounts.len() > 1 {
                    format!("The threads of the profile {profile} cannot be loaded")
                } else {
                    "The threads cannot be loaded".to_string()
                };
                problems.push(fault.told(&what));
            }
        }
    }
    if on_disk.read.is_empty()
        && let Some(error) = problems.first()
    {
        return Err(error.clone());
    }
    on_disk.is_whole = problems.is_empty();
    Ok((on_disk, problems))
}

impl Conversations for LocalConversations {
    fn changed(&self) -> UnboundedReceiver<News> {
        self.shared.events.subscribe()
    }

    fn profiles(&self) -> Result<Vec<Profile>, Error> {
        let known = self.shared.accounts.known().into_iter();
        // The settings can have changed, so that some account has no profile any more.
        self.shared.wake_keeper();
        Ok(known.map(|it| it.profile).collect())
    }

    fn threads(
        &self,
        workspace: &WorkspaceId,
    ) -> Result<Listing<Thread, Error>, Error> {
        let of = self.workspaces.find(workspace)?;
        self.list(of.owner(), &of.main)
    }

    fn add(
        &self,
        workspace: &WorkspaceId,
        profile: &ProfileId,
        preset: Option<&Preset>,
    ) -> Result<Thread, Error> {
        let of = self.workspaces.find(workspace)?;
        self.make(of.owner(), &of.cwd, profile, preset)
    }

    fn patch(
        &self,
        cwd: &Path,
        path: &str,
        edit: &FileEdit,
    ) -> Result<Patch, transcript::Error> {
        transcript::patch(cwd, path, edit)
    }

    fn read(&self, id: &ThreadId) -> Result<ThreadDetail, Error> {
        let talk = self.shared.talk(id)?;
        self.shared.read(&talk)?;
        let models = account_of(&talk).choices().models;
        Ok(talk.state.lock().detail(models))
    }

    fn retitle(&self, id: &ThreadId, title: &str) -> Result<(), Error> {
        let title = checked_title(title)?.to_string();
        let talk = self.shared.talk(id)?;
        if !talk.state.lock().is_new {
            store_title(&talk, &title)?;
        }
        self.shared.change(&talk, |state| {
            state.title_to_give = state.is_new.then(|| title.clone());
            state.thread.title = title;
        });
        Ok(())
    }

    fn put_away(&self, id: &ThreadId, is_archived: bool) -> Result<(), Error> {
        let talk = self.shared.talk(id)?;
        let (is_new, is_blank, is_busy) = {
            let state = talk.state.lock();
            (state.is_new, state.is_blank(), state.is_busy())
        };
        if is_archived && is_busy {
            return Err(Error::Working);
        }
        if !is_new {
            let conversation = id.to_string();
            let done = account_of(&talk).call(CALL, move |claude| {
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
            done.map_err(|it| gone_or(&talk, it, "The archive was not changed"))?;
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

    fn watch(&self, id: Option<&ThreadId>) {
        *self.shared.watched.lock() = id.cloned();
        self.shared.wake_keeper();
    }

    fn start(&self, id: &ThreadId) -> Result<(), Error> {
        let talk = self.shared.talk(id)?;
        self.shared.open(&talk)
    }

    fn keep_draft(&self, id: &ThreadId, text: &str) -> Result<(), Error> {
        let talk = self.shared.talk(id)?;
        self.shared.change(&talk, |state| {
            state.is_unsaved |= state.draft != text;
            state.draft = text.to_string();
        });
        Ok(())
    }

    fn busy(&self) -> Vec<(WorkspaceId, Thread)> {
        let talks: Vec<_> = self.shared.talks.lock().values().cloned().collect();
        let busy = talks.iter().filter_map(|talk| {
            let state = talk.state.lock();
            state
                .has_work()
                .then(|| (state.workspace.clone(), state.thread.clone()))
        });
        busy.collect()
    }

    fn send(&self, id: &ThreadId, text: &str, mode: SendMode) -> Result<(), Error> {
        let text = text.trim();
        if text.is_empty() {
            return Err(Error::Empty);
        }
        // It would leave this thread with another conversation than the one it is known by.
        if begins_anew(text) {
            return Err(Error::BeginsAnew);
        }
        let talk = self.shared.talk(id)?;
        let has_begun = self.shared.change(&talk, |state| {
            // It was kept while it was being written.
            if state.draft.trim() == text {
                state.draft.clear();
            }
            state.send(text.to_string(), mode)
        });
        if has_begun {
            self.shared.deliver_or_return(&talk, text)?;
        }
        self.shared.go_on(&talk);
        Ok(())
    }

    fn take_queued(&self, id: &ThreadId, message: u64) -> Result<String, Error> {
        let talk = self.shared.talk(id)?;
        let taken = self.shared.take_queued(&talk, message)?;
        // What was behind it need not wait any more.
        self.shared.go_on(&talk);
        Ok(taken)
    }

    fn clear_queue(&self, id: &ThreadId) -> Result<(), Error> {
        let talk = self.shared.talk(id)?;
        // The last ones first, so that none of them leaves meanwhile.
        let messages: Vec<_> = {
            let state = talk.state.lock();
            state.queue.messages.iter().rev().map(|it| it.id).collect()
        };
        for message in messages {
            match self.shared.take_queued(&talk, message) {
                // It is in the conversation, or will be in a moment.
                Ok(_) | Err(Error::NotQueued | Error::AlreadyRead) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn raise_queued(&self, id: &ThreadId, message: u64) -> Result<(), Error> {
        let talk = self.shared.talk(id)?;
        self.shared.change(&talk, |state| {
            let is_here = state.queue.raise(message);
            state.is_unsaved |= is_here;
            is_here.then_some(()).ok_or(Error::NotQueued)
        })
    }

    fn send_queued(&self, id: &ThreadId, message: u64) -> Result<(), Error> {
        let talk = self.shared.talk(id)?;
        self.shared.change(&talk, |state| {
            let is_here = state.queue.hurry(message);
            state.is_unsaved |= is_here;
            is_here.then_some(()).ok_or(Error::NotQueued)
        })?;
        self.shared.go_on(&talk);
        Ok(())
    }

    fn choose(&self, id: &ThreadId, option: &ChatOption) -> Result<(), Error> {
        let talk = self.shared.talk(id)?;
        let _opening = talk.opening.lock();
        self.choose_now(&talk, option, false)
    }

    fn apply(&self, id: &ThreadId, preset: &Preset) -> Result<(), Error> {
        let talk = self.shared.talk(id)?;
        let opening = talk.opening.lock();
        // First, so that Claude starts again with all the choices.
        let session = self
            .shared
            .change(&talk, |state| state.begin_with(preset.system.as_ref()));
        let was_open = session.is_some();
        drop(session);
        let mut refused = Vec::new();
        let chosen = choices_of(preset).iter().try_for_each(|option| {
            match self.choose_now(&talk, option, true) {
                Err(error @ Error::NotTaken { .. }) => {
                    refused.push(error.to_string());
                    Ok(())
                }
                chosen => chosen,
            }
        });
        if !refused.is_empty() {
            let note = refused.join(". ");
            self.shared.change(&talk, |state| state.note = Some(note));
        }
        drop(opening);
        if was_open && let Err(error) = self.shared.open(&talk) {
            // The thread itself has it, and the choices hold.
            tracing::warn!(
                thread = id.as_str(),
                error = &error as &dyn std::error::Error,
                "Claude did not start again with a preset"
            );
        }
        chosen
    }

    fn stop(&self, id: &ThreadId) -> Result<(), Error> {
        let talk = self.shared.talk(id)?;
        let session = self.shared.change(&talk, |state| {
            if !state.is_busy() {
                return Err(Error::Finished);
            }
            state.stop();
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

    fn answer(
        &self,
        id: &ThreadId,
        request: &str,
        decision: &Decision,
    ) -> Result<(), Error> {
        let talk = self.shared.talk(id)?;
        self.shared
            .change(&talk, |state| state.answer(request, decision))?;
        // What was to be read in this turn had to wait for it.
        self.shared.go_on(&talk);
        Ok(())
    }

    fn forget(&self, workspace: &WorkspaceId) {
        for talk in self.shared.talks_of(workspace) {
            self.shared.talks.lock().remove(&talk.id);
            let session = talk.state.lock().put_away();
            drop(session);
        }
    }
}
