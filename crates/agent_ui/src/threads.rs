//! The threads of the projects: what the bridge lists and tells about them, and which of them
//! ended while the user did not look.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use bridge::agent::{Archive, StatusChanged, Thread, ThreadList, ThreadStatus};
use bridge::session::SessionId;
use floem::reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith};

/// What a list says about a thread. The later in this order, the more it needs the user, so the
/// state of a project is the greatest of its threads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ThreadState {
    /// It does nothing, and the user knows.
    Idle,
    /// It ended a turn that the user has not seen.
    Unread,
    /// Its agent works.
    Working,
    /// Its agent waits for the user.
    Waiting,
    /// Its last turn failed.
    Failed,
}

/// A thread of a project as a list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadInfo {
    /// What the bridge says about it.
    pub thread: Thread,
    /// It ended a turn that the user has not seen.
    pub unread: bool,
}

impl ThreadInfo {
    /// What a list says about it.
    pub fn state(&self) -> ThreadState {
        state(self.thread.status, self.unread)
    }
}

fn state(status: ThreadStatus, unread: bool) -> ThreadState {
    match status {
        ThreadStatus::Failed => ThreadState::Failed,
        ThreadStatus::Waiting => ThreadState::Waiting,
        ThreadStatus::Working => ThreadState::Working,
        ThreadStatus::Idle if unread => ThreadState::Unread,
        ThreadStatus::Idle => ThreadState::Idle,
    }
}

/// The threads of a project.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectThreads {
    /// The newest first.
    pub threads: Vec<Thread>,
    /// The cursor of those after these.
    pub next: Option<String>,
    /// Whether they are being listed.
    pub loading: bool,
    /// Why they could not be listed, for the user.
    pub error: Option<String>,
    /// Whether they were listed. Before that only those that ran since are known.
    pub listed: bool,
    /// The panel that is listing them.
    by: Option<PanelKey>,
}

/// The number of a panel among those that share [`Threads`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PanelKey(u64);

/// The threads of every project that was asked for. Cheap to copy; all copies are the same.
///
/// More panels can share one, see [`AgentPanelOptions::threads`](crate::AgentPanelOptions::threads):
/// each has a bridge of its own, which lists the threads of any project but knows only of its own
/// agents what they do.
#[derive(Debug, Clone, Copy)]
pub struct Threads {
    projects: RwSignal<HashMap<PathBuf, ProjectThreads>>,
    unread: RwSignal<HashSet<SessionId>>,
    /// What the agents that run told last, each with the panel it runs in.
    told: RwSignal<HashMap<SessionId, (PanelKey, ThreadStatus)>>,
    last_panel: RwSignal<u64>,
}

impl Threads {
    /// None are known yet. Their signals live in `cx`.
    pub fn new(cx: Scope) -> Self {
        Self {
            projects: cx.create_rw_signal(HashMap::new()),
            unread: cx.create_rw_signal(HashSet::new()),
            told: cx.create_rw_signal(HashMap::new()),
            last_panel: cx.create_rw_signal(0),
        }
    }

    /// The key of another panel that shares them.
    pub(crate) fn panel(&self) -> PanelKey {
        let last = self.last_panel.get_untracked() + 1;
        self.last_panel.set(last);
        PanelKey(last)
    }

    /// What is known about the threads of the project at `cwd`. Reactive.
    pub fn project(&self, cwd: &Path) -> ProjectThreads {
        self.projects
            .with(|projects| projects.get(cwd).cloned().unwrap_or_default())
    }

    /// The threads of the project at `cwd`, the newest first. Reactive.
    pub fn infos(&self, cwd: &Path) -> Vec<ThreadInfo> {
        let project = self.project(cwd);
        self.unread.with(|unread| {
            let of = |thread: Thread| ThreadInfo {
                unread: unread.contains(&thread.id),
                thread,
            };
            project.threads.into_iter().map(of).collect()
        })
    }

    /// The state of the thread of the project at `cwd` that needs the user most. Reactive.
    pub fn state(&self, cwd: &Path) -> ThreadState {
        self.unread.with(|unread| {
            self.projects.with(|projects| {
                let threads =
                    projects.get(cwd).into_iter().flat_map(|of| &of.threads);
                let states = threads
                    .map(|thread| state(thread.status, unread.contains(&thread.id)));
                states.max().unwrap_or(ThreadState::Idle)
            })
        })
    }

    /// The thread `id` of the project at `cwd`, if it is known. Reactive.
    pub fn info(&self, cwd: &Path, id: &SessionId) -> Option<ThreadInfo> {
        let thread = self.projects.with(|projects| {
            let mut threads = projects.get(cwd)?.threads.iter();
            threads.find(|thread| thread.id == *id).cloned()
        })?;
        let unread = self.unread.with(|unread| unread.contains(id));
        Some(ThreadInfo { thread, unread })
    }

    pub(crate) fn find(&self, id: &SessionId) -> Option<Thread> {
        self.projects.with_untracked(|projects| {
            projects
                .values()
                .flat_map(|project| &project.threads)
                .find(|thread| thread.id == *id)
                .cloned()
        })
    }

    pub(crate) fn listing(&self, cwd: &Path, by: PanelKey) {
        self.projects.update(|projects| {
            let project = projects.entry(cwd.to_path_buf()).or_default();
            project.loading = true;
            project.by = Some(by);
        });
    }

    /// Takes a page of the threads of the project; `first` replaces those there are.
    pub(crate) fn listed(
        &self,
        cwd: &Path,
        first: bool,
        page: Result<ThreadList, String>,
    ) {
        let told = self.told.get_untracked();
        self.projects.update(|projects| {
            let project = projects.entry(cwd.to_path_buf()).or_default();
            project.loading = false;
            project.by = None;
            match page {
                Ok(page) => {
                    project.listed = true;
                    project.error = None;
                    project.next = page.next_cursor;
                    if first {
                        project.threads.clear();
                    }
                    // A thread may have moved to another page meanwhile.
                    let new = |thread: &Thread| {
                        !project.threads.iter().any(|known| known.id == thread.id)
                    };
                    let mut threads: Vec<_> =
                        page.threads.into_iter().filter(new).collect();
                    for thread in &mut threads {
                        // The bridge that lists it need not be the one that runs it.
                        if let Some((_, status)) = told.get(&thread.id) {
                            thread.status = *status;
                        }
                    }
                    project.threads.extend(threads);
                    sort(&mut project.threads);
                }
                Err(message) => project.error = Some(message),
            }
        });
    }

    /// A thread that runs in the panel `by` has another status. `seen` says that the user looks
    /// at it. One that is not known is new, and is listed from its first message, which gives it
    /// a title.
    pub(crate) fn status_changed(
        &self,
        changed: &StatusChanged,
        seen: bool,
        by: PanelKey,
    ) {
        let StatusChanged {
            thread: id,
            cwd,
            status,
            title,
            updated_at,
        } = changed;
        self.told.update(|told| {
            told.insert(id.clone(), (by, *status));
        });
        let mut before = ThreadStatus::Idle;
        self.projects.update(|projects| {
            let has = |project: &ProjectThreads| {
                project.threads.iter().any(|of| of.id == *id)
            };
            // The folder of its project first: agents without a bridge may count their threads
            // from one, each its own.
            let folder = Some(cwd)
                .filter(|cwd| projects.get(*cwd).is_some_and(has))
                .or_else(|| {
                    let mut all = projects.iter();
                    all.find(|(_, project)| has(project)).map(|(cwd, _)| cwd)
                })
                .unwrap_or(cwd)
                .clone();
            let project = projects.entry(folder).or_default();
            match project.threads.iter_mut().find(|of| of.id == *id) {
                Some(thread) => {
                    before = thread.status;
                    thread.status = *status;
                    thread.updated_at.clone_from(updated_at);
                    if let Some(title) = title {
                        thread.title.clone_from(title);
                    }
                }
                None => {
                    let Some(title) = title else {
                        return;
                    };
                    project.threads.push(Thread {
                        id: id.clone(),
                        title: title.clone(),
                        cwd: cwd.clone(),
                        updated_at: updated_at.clone(),
                        status: *status,
                        profile: None,
                    });
                }
            }
            sort(&mut project.threads);
        });
        let worked = matches!(before, ThreadStatus::Working | ThreadStatus::Waiting);
        let ended = matches!(status, ThreadStatus::Idle | ThreadStatus::Failed);
        if worked && ended && !seen {
            self.unread.update(|unread| {
                unread.insert(id.clone());
            });
        }
    }

    /// The threads that ended a turn the user has not seen.
    pub fn unread(&self) -> RwSignal<HashSet<SessionId>> {
        self.unread
    }

    /// The user looks at the thread.
    pub(crate) fn seen(&self, id: &SessionId) {
        if self.unread.with_untracked(|unread| unread.contains(id)) {
            self.unread.update(|unread| {
                unread.remove(id);
            });
        }
    }

    /// The bridge of the panel `by`, which ran them, has ended.
    pub(crate) fn lost(&self, by: PanelKey) {
        self.stopped(by, ThreadStatus::Failed);
    }

    /// The panel `by` is no more, nor is its bridge.
    pub(crate) fn closed(&self, by: PanelKey) {
        self.stopped(by, ThreadStatus::Idle);
        self.projects.update(|projects| {
            for project in projects.values_mut() {
                if project.by == Some(by) {
                    project.by = None;
                    project.loading = false;
                }
            }
        });
    }

    /// Those that ran in the panel `by` do not any more, and are `now` if they did something.
    fn stopped(&self, by: PanelKey, now: ThreadStatus) {
        let mut stopped = HashSet::new();
        self.told.update(|told| {
            told.retain(|id, (panel, _)| {
                let stays = *panel != by;
                if !stays {
                    stopped.insert(id.clone());
                }
                stays
            });
        });
        self.projects.update(|projects| {
            let threads = projects.values_mut().flat_map(|of| &mut of.threads);
            for thread in threads.filter(|thread| stopped.contains(&thread.id)) {
                if matches!(
                    thread.status,
                    ThreadStatus::Working | ThreadStatus::Waiting
                ) {
                    thread.status = now;
                }
            }
        });
    }

    pub(crate) fn renamed(&self, id: &SessionId, title: &str) {
        self.projects.update(|projects| {
            let mut threads = projects.values_mut().flat_map(|of| &mut of.threads);
            if let Some(thread) = threads.find(|thread| thread.id == *id) {
                thread.title = title.to_string();
            }
        });
    }

    pub(crate) fn archived(&self, archive: &Archive) {
        self.seen(&archive.thread);
        self.projects.update(|projects| {
            for project in projects.values_mut() {
                project.threads.retain(|of| of.id != archive.thread);
            }
        });
    }
}

/// The newest first. The times are all in UTC and of one format, so they compare as text.
fn sort(threads: &mut [Thread]) {
    threads.sort_by(|one, other| other.updated_at.cmp(&one.updated_at));
}
