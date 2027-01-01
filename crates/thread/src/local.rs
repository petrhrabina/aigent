//! The conversations of the Claude Code of the person.

use std::cmp::Reverse;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use claude_agent::{Claude, Page};
use db::Database;
use futures::channel::mpsc::UnboundedReceiver;
use futures::future::join_all;
use git::Patch;
use loadable::Listing;
use page::LocalPages;
use parking_lot::Mutex;
use process::Environment;
use project::ProjectId;
use serde_json::json;
use transcript::FileEdit;
use uuid::Uuid;
use workspace::WorkspaceId;
use worktree::{WorktreeId, repository};

use crate::choices::sdk_mode;
use crate::claude::within;
use crate::presets::choices_of;
use crate::shared::{
    CALL, READING, Shared, changed, not_changed, offered, option_name,
};
use crate::table::Meta;
use crate::talk::{NEW_THREAD, Talk};
use crate::{
    ChatOption, ChatOptions, ClaudeSettings, Conversations, Decision, Error, News,
    Preset, Profile, ProfileId, SendMode, Thread, ThreadDetail, ThreadId,
    begins_anew, checked_title, main_thread,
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

/// Conversations of Claude Code on this computer. One Claude serves all of them. It starts with the first
/// use, and ends with this.
pub struct LocalConversations {
    shared: Arc<Shared>,
    workspaces: workspace::LocalStore,
    projects: project::LocalStore,
    /// Held while the main thread of a worktree is looked for and made.
    making: Mutex<()>,
}

impl LocalConversations {
    /// Starts nothing of Claude yet.
    ///
    /// # Errors
    ///
    /// Fails when the system does not give a thread that closes idle sessions.
    pub fn open(setup: Setup) -> Result<Self, Error> {
        let (workspaces, projects) = (
            workspace::LocalStore::new(setup.database.clone()),
            project::LocalStore::new(setup.database.clone()),
        );
        Ok(Self {
            shared: Shared::start(setup)?,
            workspaces,
            projects,
            making: Mutex::default(),
        })
    }

    /// Gives the same Claude to who is no thread. That call waits for its start.
    pub fn claude(
        &self,
    ) -> impl Fn() -> Result<Claude, Error> + Send + Sync + use<> {
        let shared = self.shared.clone();
        move || {
            let claude = shared.account.claude();
            claude.map_err(|it| it.told("Claude cannot be asked"))
        }
    }

    /// The threads of the workspace over the folder `cwd`, also those of the other worktrees of its
    /// repository, and of those that are gone, the last used first.
    fn list(
        &self,
        workspace: &WorkspaceId,
        cwd: &Path,
    ) -> Result<Vec<Thread>, Error> {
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
        let metas = self.shared.table.metas()?;
        self.shared
            .take_over(workspace, cwd, &stored, metas, &known);
        self.shared.keep_folders(workspace, cwd, &known);
        let talks = self.shared.talks_of(workspace);
        let mut threads: Vec<_> = talks
            .iter()
            .map(|it| it.state.lock().thread.clone())
            .collect();
        threads.sort_by_key(|it| Reverse(it.modified));
        Ok(threads)
    }

    /// A new thread in the folder. One that nobody has written anything to is given again, so that they
    /// do not pile up. It starts anew when the preset is another one than when it was made.
    fn make(
        &self,
        workspace: &WorkspaceId,
        cwd: &Path,
        preset: Option<&Preset>,
    ) -> Result<Thread, Error> {
        let options = self.options_of_new(preset)?;
        for talk in self.shared.talks_of(workspace) {
            let (is_free, is_same) = {
                let state = talk.state.lock();
                let is_free = state.is_blank()
                    && !state.is_placed
                    && !state.thread.archived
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
            ..Shared::blank(id, cwd)
        };
        let talk = self.shared.add(workspace, thread.clone(), true);
        let mut state = talk.state.lock();
        state.options = options;
        state.made_with = preset.cloned();
        Ok(thread)
    }

    /// What the preset does not name is as without it. What Claude does not offer is told when it starts.
    fn options_of_new(&self, preset: Option<&Preset>) -> Result<ChatOptions, Error> {
        let choices = self.shared.choices.lock().clone();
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

    /// Chooses one thing. [`Talk::opening`] has to be held: a Claude that is just starting was told of the
    /// options before. `is_checked` refuses what a running Claude has not offered.
    fn choose_now(
        &self,
        talk: &Talk,
        option: &ChatOption,
        is_checked: bool,
    ) -> Result<(), Error> {
        let models = self.shared.choices.lock().models.clone();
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
            self.shared.know(|known| {
                (known.model, known.effort) = (options.model, options.effort);
            });
        }
        Ok(())
    }
}

impl Conversations for LocalConversations {
    fn changed(&self) -> UnboundedReceiver<News> {
        self.shared.events.subscribe()
    }

    fn profiles(&self) -> Result<Vec<Profile>, Error> {
        Ok(vec![self.shared.account.profile()])
    }

    fn threads(
        &self,
        workspace: &WorkspaceId,
        _: &ProfileId,
    ) -> Result<Listing<Thread, Error>, Error> {
        let cwd = self.workspaces.find(workspace)?.cwd;
        Ok(self.list(workspace, &cwd)?.into())
    }

    fn add(
        &self,
        workspace: &WorkspaceId,
        _: &ProfileId,
        preset: Option<&Preset>,
    ) -> Result<Thread, Error> {
        let cwd = self.workspaces.find(workspace)?.cwd;
        self.make(workspace, &cwd, preset)
    }

    fn of_worktree(
        &self,
        workspace: &WorkspaceId,
        id: &WorktreeId,
        _: &ProfileId,
        preset: Option<&Preset>,
    ) -> Result<Thread, Error> {
        let row = self.workspaces.find(workspace)?;
        let worktree = self.shared.worktrees.find(&row.cwd, id)?;
        // Two clicks are to make one thread.
        let _one = self.making.lock();
        let known = self.list(&row.id, &row.cwd)?;
        if let Some(thread) = main_thread(&worktree, &known) {
            return Ok(thread.clone());
        }
        if worktree.missing {
            return Err(Error::NoWorktreeFolder);
        }
        self.make(&row.id, &worktree.cwd, preset)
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
        let models = self.shared.choices.lock().models.clone();
        Ok(talk.state.lock().detail(models))
    }

    fn retitle(&self, id: &ThreadId, title: &str) -> Result<(), Error> {
        let title = checked_title(title)?.to_string();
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

    fn move_to(
        &self,
        id: &ThreadId,
        project: Option<&ProjectId>,
    ) -> Result<(), Error> {
        let talk = self.shared.talk(id)?;
        if let Some(project) = project {
            let workspace = talk.state.lock().workspace.clone();
            let main = self.projects.find(project)?.main;
            if self.workspaces.find(&workspace)?.cwd != main {
                return Err(Error::Elsewhere);
            }
        }
        {
            // The user is to know when it is not kept.
            let _saving = talk.saving.lock();
            let meta = Meta {
                project: project.cloned(),
                is_placed: true,
                ..talk.state.lock().meta()
            };
            self.shared.table.set(&meta)?;
        }
        self.shared.change(&talk, |state| {
            state.is_placed = true;
            state.thread.project = project.cloned();
        });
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
