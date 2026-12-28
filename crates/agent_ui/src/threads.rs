//! The threads of the projects: what the bridge lists and tells about them, and which of them
//! ended while the user did not look.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use acp::SessionId;
use bridge::agent::{Archive, StatusChanged, Thread, ThreadList, ThreadStatus};
use floem::reactive::{RwSignal, Scope, SignalUpdate, SignalWith};

/// A thread of a project as a list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadInfo {
    /// What the bridge says about it.
    pub thread: Thread,
    /// It ended a turn that the user has not seen.
    pub unread: bool,
}

/// The threads of a project.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ProjectThreads {
    /// The newest first.
    pub(crate) threads: Vec<Thread>,
    /// The cursor of those after these.
    pub(crate) next: Option<String>,
    pub(crate) loading: bool,
    /// Why they could not be listed, for the user.
    pub(crate) error: Option<String>,
}

/// The threads of every project that was asked for. Cheap to copy; all copies are the same.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Threads {
    projects: RwSignal<HashMap<PathBuf, ProjectThreads>>,
    unread: RwSignal<HashSet<SessionId>>,
}

impl Threads {
    pub(crate) fn new(cx: Scope) -> Self {
        Self {
            projects: cx.create_rw_signal(HashMap::new()),
            unread: cx.create_rw_signal(HashSet::new()),
        }
    }

    /// What is known about the threads of the project at `cwd`. Reactive.
    pub(crate) fn project(&self, cwd: &Path) -> ProjectThreads {
        self.projects
            .with(|projects| projects.get(cwd).cloned().unwrap_or_default())
    }

    /// The threads of the project at `cwd`, the newest first. Reactive.
    pub(crate) fn infos(&self, cwd: &Path) -> Vec<ThreadInfo> {
        let project = self.project(cwd);
        self.unread.with(|unread| {
            let of = |thread: Thread| ThreadInfo {
                unread: unread.contains(&thread.id),
                thread,
            };
            project.threads.into_iter().map(of).collect()
        })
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

    pub(crate) fn listing(&self, cwd: &Path) {
        self.projects.update(|projects| {
            projects.entry(cwd.to_path_buf()).or_default().loading = true;
        });
    }

    /// Takes a page of the threads of the project; `first` replaces those there are.
    pub(crate) fn listed(
        &self,
        cwd: &Path,
        first: bool,
        page: Result<ThreadList, String>,
    ) {
        self.projects.update(|projects| {
            let project = projects.entry(cwd.to_path_buf()).or_default();
            project.loading = false;
            match page {
                Ok(page) => {
                    project.error = None;
                    project.next = page.next_cursor;
                    if first {
                        project.threads.clear();
                    }
                    // A thread may have moved to another page meanwhile.
                    let new = |thread: &Thread| {
                        !project.threads.iter().any(|known| known.id == thread.id)
                    };
                    let threads: Vec<_> =
                        page.threads.into_iter().filter(new).collect();
                    project.threads.extend(threads);
                    sort(&mut project.threads);
                }
                Err(message) => project.error = Some(message),
            }
        });
    }

    /// A thread has another status. `seen` says that the user looks at it. One that is not
    /// known is new, and is listed from its first message, which gives it a title.
    pub(crate) fn status_changed(&self, changed: &StatusChanged, seen: bool) {
        let StatusChanged {
            thread: id,
            cwd,
            status,
            title,
            updated_at,
        } = changed;
        let mut before = ThreadStatus::Idle;
        self.projects.update(|projects| {
            let known = projects
                .values_mut()
                .find(|project| project.threads.iter().any(|of| of.id == *id));
            let project = match known {
                Some(project) => project,
                None => projects.entry(cwd.clone()).or_default(),
            };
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
    pub(crate) fn unread(&self) -> RwSignal<HashSet<SessionId>> {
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

    /// The bridge that ran them has ended.
    pub(crate) fn lost(&self) {
        self.projects.update(|projects| {
            let threads = projects.values_mut().flat_map(|of| &mut of.threads);
            for thread in threads {
                if matches!(
                    thread.status,
                    ThreadStatus::Working | ThreadStatus::Waiting
                ) {
                    thread.status = ThreadStatus::Failed;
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
