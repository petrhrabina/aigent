//! The threads of the world, whose Claude is a simulation.

use std::io;
use std::path::Path;
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, SystemTime};

use futures::channel::mpsc::UnboundedReceiver;
use git::Patch;
use loadable::Listing;
use project::ProjectId;
use thread::{
    ChatOption, Conversations, Decision, Error, News, Preset, Profile, ProfileId,
    SendMode, Thread, ThreadDetail, ThreadId, ThreadStatus, checked_title,
    main_thread,
};
use transcript::{FileEdit, Item};
use workspace::{Workspace, WorkspaceId};
use worktree::WorktreeId;

use crate::chat::{Chat, Clock};
use crate::{Data, FakeWorld, documents, world};

/// The name of a thread nobody has written anything to yet.
const NEW_THREAD: &str = "New thread";

impl FakeWorld {
    /// Gives a thread any items and a state, and says that it has changed. So a test can stream an
    /// answer in its own steps.
    ///
    /// # Errors
    ///
    /// [`Error::Unknown`] when there is no such thread.
    pub fn give_items(
        &self,
        thread: &ThreadId,
        items: Vec<Arc<Item>>,
        status: ThreadStatus,
    ) -> Result<(), Error> {
        self.change_chat(thread, |chat, _| {
            chat.give(items, status);
            Ok(())
        })?;
        // Also when only the items are others.
        self.threads_changed.send(&News::Changed(thread.clone()));
        Ok(())
    }

    /// Changes the threads, lets them go on and tells of those that are another now.
    pub(crate) fn change_threads<T>(
        &self,
        change: impl FnOnce(&mut Data, Clock) -> T,
    ) -> T {
        let mut data = self.answer();
        let before = data.threads.clone();
        let clock = self.clock();
        let result = change(&mut data, clock);
        data.advance_chats(clock);
        for (_, thread) in &before {
            if thread.status == ThreadStatus::Working {
                let thread = thread.id.clone();
                self.threads_changed.send(&News::Changed(thread));
            }
        }
        self.tell_threads(&before, &data);
        result
    }

    /// The data in which the conversations got as far as they should have. What has changed by that is told, as
    /// the next one would not find it any more.
    fn threads_now(&self) -> (MutexGuard<'_, Data>, Clock) {
        let mut data = self.answer();
        let before = data.threads.clone();
        let clock = self.clock();
        data.advance_chats(clock);
        self.tell_threads(&before, &data);
        (data, clock)
    }

    /// Tells of the threads that are another than they were. It is done before others get to the data, so that
    /// the news come in the order of the changes.
    fn tell_threads(&self, before: &[(WorkspaceId, Thread)], data: &Data) {
        for (workspace, thread) in &data.threads {
            let known = before.iter().find(|(_, it)| it.id == thread.id);
            let Some((_, known)) = known.filter(|(_, it)| it != thread) else {
                continue;
            };
            self.threads_changed.send(&News::Changed(thread.id.clone()));
            self.threads_changed.send(&News::Listed {
                workspace: workspace.clone(),
                thread: thread.clone(),
                was: known.status,
            });
        }
    }

    /// Changes a conversation and by it the thread in the list too.
    fn change_chat<T>(
        &self,
        id: &ThreadId,
        change: impl FnOnce(&mut Chat, Clock) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.change_threads(|data, clock| {
            data.advance_chats(clock);
            change(data.chat_mut(id)?, clock)
        })
    }
}

impl Data {
    fn known_workspace(&self, id: &WorkspaceId) -> Result<&Workspace, Error> {
        let mut workspaces = self.workspaces.iter().map(|(it, _)| it);
        let found = workspaces.find(|it| it.id == *id);
        found.ok_or_else(|| workspace::Error::Unknown(id.clone()).into())
    }

    /// By the folder, as it need not be in a project.
    fn workspace_of_worktree(&self, id: &WorktreeId) -> Result<WorkspaceId, Error> {
        let mut worktrees = self.worktrees.iter();
        let cwd = &worktrees
            .find(|it| it.id == *id)
            .ok_or_else(|| worktree::Error::Unknown(id.clone()))?
            .cwd;
        let mut workspaces = self.workspaces.iter().map(|(it, _)| it);
        let of = workspaces.find(|it| cwd.starts_with(&it.cwd));
        Ok(of.ok_or(Error::NoWorktreeFolder)?.id.clone())
    }

    fn thread_mut(
        &mut self,
        id: &ThreadId,
    ) -> Result<&mut (WorkspaceId, Thread), Error> {
        self.threads
            .iter_mut()
            .find(|(_, thread)| thread.id == *id)
            .ok_or_else(|| Error::Unknown(id.clone()))
    }

    fn chat_mut(&mut self, id: &ThreadId) -> Result<&mut Chat, Error> {
        self.chats
            .get_mut(id)
            .ok_or_else(|| Error::Unknown(id.clone()))
    }

    fn advance_chats(&mut self, clock: Clock) {
        for (_, thread) in &mut self.threads {
            let Some(chat) = self.chats.get_mut(&thread.id) else {
                continue;
            };
            chat.advance(clock);
            let was_busy = matches!(
                thread.status,
                ThreadStatus::Working | ThreadStatus::Waiting
            );
            thread.status = chat.status();
            if was_busy
                && matches!(thread.status, ThreadStatus::Idle | ThreadStatus::Failed)
                && self.watched.as_ref() != Some(&thread.id)
            {
                thread.unread = true;
            }
            thread.modified = chat.modified().unwrap_or(thread.modified);
            // A new thread is named by its first message.
            if thread.title == NEW_THREAD
                && let Some(title) = chat.title()
            {
                thread.title = title;
            }
        }
    }

    fn new_thread(
        &mut self,
        workspace: &WorkspaceId,
        profile: &ProfileId,
        cwd: &Path,
        preset: Option<&Preset>,
    ) -> Thread {
        let thread = Thread {
            id: ThreadId::new(self.new_id("thread")),
            profile: profile.clone(),
            title: NEW_THREAD.to_string(),
            cwd: cwd.to_path_buf(),
            project: None,
            status: ThreadStatus::Idle,
            created: SystemTime::now(),
            modified: SystemTime::now(),
            archived: false,
            unread: false,
        };
        self.chats
            .insert(thread.id.clone(), Chat::with_preset(preset));
        self.threads.push((workspace.clone(), thread.clone()));
        thread
    }
}

impl FakeWorld {
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    pub(crate) fn add_thread(
        &self,
        workspace: &WorkspaceId,
        profile: &str,
        cwd: &str,
        project: Option<&ProjectId>,
        title: &str,
        status: ThreadStatus,
        age: Duration,
        archived: bool,
    ) {
        let modified = SystemTime::now() - age;
        let chat = Chat::seeded(title, status, modified, self.now());
        let mut data = self.data();
        let thread = Thread {
            id: ThreadId::new(data.new_id("thread")),
            profile: ProfileId::new(profile),
            title: title.to_string(),
            cwd: cwd.into(),
            project: project.cloned(),
            status,
            created: modified,
            modified,
            archived,
            unread: false,
        };
        data.chats.insert(thread.id.clone(), chat);
        data.threads.push((workspace.clone(), thread));
    }

    pub(crate) fn damage_thread(&self, workspace: &WorkspaceId, file: &str) {
        self.data()
            .damaged_threads
            .insert(workspace.clone(), file.to_string());
    }

    /// The threads fail to load when the window reads them by itself, and once more when the user comes.
    pub(crate) fn fail_threads(&self, workspace: &WorkspaceId) {
        self.data().failing_threads.insert(workspace.clone(), 2);
    }
}

impl Conversations for FakeWorld {
    fn changed(&self) -> UnboundedReceiver<News> {
        self.threads_changed.subscribe()
    }

    fn profiles(&self) -> Result<Vec<Profile>, Error> {
        Ok(self.answer().profiles.clone())
    }

    fn threads(
        &self,
        workspace: &WorkspaceId,
        profile: &ProfileId,
    ) -> Result<Listing<Thread, Error>, Error> {
        let (mut data, _) = self.threads_now();
        data.known_workspace(workspace)?;
        if let Some(left) = data.failing_threads.get_mut(workspace)
            && *left > 0
        {
            *left -= 1;
            return Err(Error::claude(
                "The threads cannot be loaded",
                Error::claude(
                    "cannot read ~/.claude/projects",
                    io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "permission denied (os error 13)",
                    ),
                ),
            ));
        }

        let mut threads: Vec<_> = data
            .threads
            .iter()
            .filter(|(owner, thread)| {
                owner == workspace && thread.profile == *profile
            })
            .map(|(_, thread)| thread.clone())
            .collect();
        threads.sort_by_key(|thread| std::cmp::Reverse(thread.modified));
        let problems = data.damaged_threads.get(workspace).map(|file| {
            Error::claude(
                format!("The thread {file} cannot be read"),
                io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "EOF while parsing a string at line 1 column 87",
                ),
            )
        });
        Ok(Listing {
            items: threads,
            problems: problems.into_iter().collect(),
        })
    }

    fn read(&self, id: &ThreadId) -> Result<ThreadDetail, Error> {
        let (mut data, clock) = self.threads_now();
        let thread = data.thread_mut(id)?.1.clone();
        let chat = data.chat_mut(id)?;
        Ok(ThreadDetail {
            items: chat.items(clock),
            chat: Some(chat.detail(&thread.cwd)),
            draft: data.drafts.get(id).cloned().unwrap_or_default(),
            thread,
        })
    }

    fn add(
        &self,
        workspace: &WorkspaceId,
        profile: &ProfileId,
        preset: Option<&Preset>,
    ) -> Result<Thread, Error> {
        let mut data = self.answer();
        let cwd = data.known_workspace(workspace)?.cwd.clone();
        Ok(data.new_thread(workspace, profile, &cwd, preset))
    }

    fn of_worktree(
        &self,
        _: &WorkspaceId,
        id: &WorktreeId,
        profile: &ProfileId,
        preset: Option<&Preset>,
    ) -> Result<Thread, Error> {
        let (mut data, _) = self.threads_now();
        let worktree = data
            .worktrees
            .iter()
            .find(|worktree| worktree.id == *id)
            .cloned()
            .ok_or_else(|| worktree::Error::Unknown(id.clone()))?;
        let threads = data.threads.iter().map(|(_, thread)| thread);
        let of_profile = threads.filter(|thread| thread.profile == *profile);
        if let Some(thread) = main_thread(&worktree, of_profile) {
            return Ok(thread.clone());
        }
        if worktree.missing {
            return Err(Error::NoWorktreeFolder);
        }
        let workspace = data.workspace_of_worktree(id)?;
        Ok(data.new_thread(&workspace, profile, &worktree.cwd, preset))
    }

    fn retitle(&self, id: &ThreadId, title: &str) -> Result<(), Error> {
        let title = checked_title(title)?;
        self.change_threads(|data, _| {
            data.thread_mut(id)?.1.title = title.to_string();
            Ok(())
        })
    }

    fn put_away(&self, id: &ThreadId, is_archived: bool) -> Result<(), Error> {
        let mut data = self.answer();
        let (_, thread) = data.thread_mut(id)?;
        if thread.title.contains(world::LOCKED) {
            return Err(Error::claude(
                format!("The thread “{}” cannot be archived", thread.title),
                Error::claude(
                    "cannot write ~/.claude/archived.json",
                    io::Error::new(
                        io::ErrorKind::ReadOnlyFilesystem,
                        "read-only file system (os error 30)",
                    ),
                ),
            ));
        }
        thread.archived = is_archived;
        Ok(())
    }

    fn move_to(
        &self,
        id: &ThreadId,
        project: Option<&ProjectId>,
    ) -> Result<(), Error> {
        let mut data = self.answer();
        if let Some(project) = project {
            let known = data.projects.iter().find(|it| it.id == *project);
            let main = known
                .ok_or_else(|| project::Error::Unknown(project.clone()))?
                .main
                .clone();
            let workspace = data.thread_mut(id)?.0.clone();
            if data.known_workspace(&workspace)?.cwd != main {
                return Err(Error::Elsewhere);
            }
        }
        data.thread_mut(id)?.1.project = project.cloned();
        Ok(())
    }

    fn watch(&self, id: Option<&ThreadId>) {
        self.change_threads(|data, _| {
            data.watched = id.cloned();
            for (_, thread) in &mut data.threads {
                thread.unread &= Some(&thread.id) != id;
            }
        });
    }

    /// Nothing starts here, the simulation always runs.
    fn start(&self, id: &ThreadId) -> Result<(), Error> {
        self.answer().chat_mut(id).map(|_| ())
    }

    fn keep_draft(&self, id: &ThreadId, text: &str) -> Result<(), Error> {
        let mut data = self.answer();
        data.chat_mut(id)?;
        data.drafts.insert(id.clone(), text.to_string());
        Ok(())
    }

    fn busy(&self) -> Vec<(WorkspaceId, Thread)> {
        let mut threads = self.data().threads.clone();
        threads.retain(|(_, it)| {
            matches!(it.status, ThreadStatus::Working | ThreadStatus::Waiting)
        });
        threads
    }

    fn send(&self, id: &ThreadId, text: &str, mode: SendMode) -> Result<(), Error> {
        self.change_chat(id, |chat, clock| chat.send(text, mode, clock))?;
        self.data().drafts.remove(id);
        Ok(())
    }

    fn stop(&self, id: &ThreadId) -> Result<(), Error> {
        self.change_chat(id, Chat::stop)
    }

    fn answer(
        &self,
        id: &ThreadId,
        request: &str,
        decision: &Decision,
    ) -> Result<(), Error> {
        self.change_chat(id, |chat, clock| chat.answer(request, decision, clock))
    }

    fn choose(&self, id: &ThreadId, option: &ChatOption) -> Result<(), Error> {
        self.change_chat(id, |chat, clock| {
            chat.set_option(option.clone(), clock);
            Ok(())
        })
    }

    fn apply(&self, id: &ThreadId, preset: &Preset) -> Result<(), Error> {
        self.change_chat(id, |chat, clock| {
            chat.apply(preset, clock);
            Ok(())
        })
    }

    fn take_queued(&self, id: &ThreadId, message: u64) -> Result<String, Error> {
        self.change_chat(id, |chat, _| chat.take_queued(message))
    }

    fn clear_queue(&self, id: &ThreadId) -> Result<(), Error> {
        self.change_chat(id, |chat, _| {
            chat.clear_queue();
            Ok(())
        })
    }

    fn raise_queued(&self, id: &ThreadId, message: u64) -> Result<(), Error> {
        self.change_chat(id, |chat, _| chat.raise_queued(message))
    }

    fn send_queued(&self, id: &ThreadId, message: u64) -> Result<(), Error> {
        self.change_chat(id, |chat, clock| chat.send_queued(message, clock))
    }

    fn patch(
        &self,
        cwd: &Path,
        path: &str,
        edit: &FileEdit,
    ) -> Result<Patch, transcript::Error> {
        let files = self.answer().files_in(cwd);
        let is_there = files.is_ok_and(|it| it.text(path).is_ok());
        documents::patch_of_edit(path, edit, is_there)
    }

    /// Its threads are left, as nobody asks for them.
    fn forget(&self, _: &WorkspaceId) {}
}
