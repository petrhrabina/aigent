//! The projects the user works on and what the agents do in them, for all windows together.
//!
//! A project is a folder. One that runs has a window tab, with a proxy and a bridge of its own;
//! the others are only names in the list, and cost nothing. What is known about the threads is
//! shared by all tabs ([`Threads`]), so each can show all projects.

use std::{
    cell::RefCell,
    collections::{HashSet, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
};

use agent_ui::{AgentPanelData, ThreadInfo, ThreadState, Threads};
use app_types::{
    id::WindowTabId,
    listener::Listener,
    session::{AgentThreadsChange, ProjectInfo, ProjectsInfo},
    workspace::project_folder,
};
use bridge::session::SessionId;
use command::WindowCommand;
use db::{LapceDb, stored};
use floem::{
    peniko::Color,
    reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    window::WindowId,
};
use settings::{LapceConfig, color::LapceColor};

use crate::agent::AgentData;

pub(crate) mod rows;
pub(crate) mod view;

/// A window tab with a project.
#[derive(Clone)]
pub struct OpenProject {
    pub tab: WindowTabId,
    /// As [`project_folder`] writes it.
    pub path: PathBuf,
    pub window: WindowId,
    /// The commands of that window.
    pub window_command: Listener<WindowCommand>,
    pub agent: AgentData,
}

/// The projects. Cheap to clone; all clones are the same.
#[derive(Clone)]
pub struct ProjectsData {
    /// The threads of all projects.
    pub threads: Threads,
    list: RwSignal<Vec<ProjectInfo>>,
    /// Those with a window tab.
    open: RwSignal<Vec<OpenProject>>,
    /// Those whose folder is not there.
    missing: RwSignal<HashSet<PathBuf>>,
    /// Whether the section is unfolded.
    pub(crate) section_open: RwSignal<bool>,
    /// The height of the section, when the user gave it one.
    pub(crate) height: RwSignal<Option<f64>>,
    cx: Scope,
}

impl ProjectsData {
    /// The projects as they were stored, or the workspaces used before there was a list.
    pub fn new(cx: Scope) -> Self {
        let db = LapceDb::global();
        let info = stored("the projects", db.get_projects());
        let is_first = info.is_none();
        let info = info.unwrap_or_else(|| ProjectsInfo {
            projects: used_before(&db),
            ..ProjectsInfo::default()
        });
        let threads = Threads::new(cx);
        keep_unread(cx, &threads, db);
        let this = Self {
            threads,
            list: cx.create_rw_signal(info.projects),
            open: cx.create_rw_signal(Vec::new()),
            missing: cx.create_rw_signal(HashSet::new()),
            section_open: cx.create_rw_signal(info.open),
            height: cx.create_rw_signal(info.height),
            cx,
        };
        this.look_for_folders(is_first);
        let folded = this.clone();
        cx.create_effect(move |before: Option<bool>| {
            let open = folded.section_open.get();
            if before.is_some_and(|before| before != open) {
                folded.save();
            }
            open
        });
        this
    }

    /// Stores the list and how it is shown.
    pub(crate) fn save(&self) {
        LapceDb::global().save_projects(ProjectsInfo {
            projects: self.list.get_untracked(),
            open: self.section_open.get_untracked(),
            height: self.height.get_untracked(),
        });
    }

    pub(crate) fn unfold_section(&self) {
        if !self.section_open.get_untracked() {
            self.section_open.set(true);
        }
    }

    // -- the list ------------------------------------------------------------

    /// The projects in the user's order. Reactive.
    pub(crate) fn list(&self) -> Vec<ProjectInfo> {
        self.list.get()
    }

    /// Whether the folder of the project is not there. Reactive.
    pub(crate) fn is_missing(&self, path: &Path) -> bool {
        self.missing.with(|missing| missing.contains(path))
    }

    /// Lists the project at `path`, if it is not yet.
    pub fn add(&self, path: &Path) {
        let path = project_folder(path);
        let is_there =
            |list: &Vec<ProjectInfo>| list.iter().any(|of| of.path == path);
        if self.list.with_untracked(is_there) {
            return;
        }
        self.list.update(|list| {
            list.push(ProjectInfo {
                path,
                folded: false,
            })
        });
        self.save();
    }

    /// Takes the project off the list. Its files and threads stay.
    pub fn forget(&self, path: &Path) {
        self.list.update(|list| list.retain(|of| of.path != path));
        self.save();
    }

    /// Shows or hides the threads of the project.
    pub(crate) fn fold(&self, path: &Path, folded: bool) {
        self.list.update(|list| {
            if let Some(project) = list.iter_mut().find(|of| of.path == path) {
                project.folded = folded;
            }
        });
        self.save();
    }

    /// Puts the project before or after the one at `to`.
    pub(crate) fn move_to(&self, path: &Path, to: &Path, after: bool) {
        self.list.update(|list| move_project(list, path, to, after));
        self.save();
    }

    /// Moves the project one place up or down.
    pub(crate) fn move_by_one(&self, path: &Path, down: bool) {
        let neighbour = self.list.with_untracked(|list| {
            let at = list.iter().position(|of| of.path == path)?;
            let to = if down { at + 1 } else { at.checked_sub(1)? };
            Some(list.get(to)?.path.clone())
        });
        if let Some(neighbour) = neighbour {
            self.move_to(path, &neighbour, down);
        }
    }

    /// Looks which folders are there, on a thread of its own: one can be on a slow disk. With
    /// `only_there` the others are taken off the list.
    fn look_for_folders(&self, only_there: bool) {
        let paths: Vec<PathBuf> = self
            .list
            .with_untracked(|list| list.iter().map(|of| of.path.clone()).collect());
        if paths.is_empty() {
            return;
        }
        let this = self.clone();
        let send = self.cx.create_sender(move |missing: HashSet<PathBuf>| {
            if only_there {
                this.list
                    .update(|list| list.retain(|of| !missing.contains(&of.path)));
                this.save();
            } else if this.missing.with_untracked(|before| *before != missing) {
                this.missing.set(missing);
            }
        });
        let look = move || {
            send(paths.into_iter().filter(|path| !path.is_dir()).collect());
        };
        if let Err(err) = std::thread::Builder::new()
            .name("ProjectFolders".to_owned())
            .spawn(look)
        {
            tracing::warn!("the folders of the projects are not looked for: {err}");
        }
    }

    /// Remembers whether the folder of the project is there.
    pub fn set_missing(&self, path: &Path, is_missing: bool) {
        if self.missing.with_untracked(|all| all.contains(path)) != is_missing {
            self.missing.update(|missing| {
                if is_missing {
                    missing.insert(path.to_path_buf());
                } else {
                    missing.remove(path);
                }
            });
        }
    }

    // -- those that run ------------------------------------------------------

    /// A window tab has this project now.
    pub fn opened(&self, project: OpenProject) {
        self.add(&project.path);
        self.set_missing(&project.path, false);
        self.open.update(|open| open.push(project));
    }

    /// The window tab closes, and with it everything that runs in it.
    pub fn closed(&self, tab: WindowTabId) {
        let is_of = |project: &OpenProject| project.tab == tab;
        if !self.open.with_untracked(|open| open.iter().any(is_of)) {
            return;
        }
        self.open.update(|open| open.retain(|of| !is_of(of)));
        // It may have been the one that listed the threads.
        self.list_threads(None, false);
    }

    /// The window tabs with the project at `path`.
    pub fn tabs_of(&self, path: &Path) -> Vec<OpenProject> {
        self.open.with_untracked(|open| {
            open.iter().filter(|of| of.path == path).cloned().collect()
        })
    }

    /// Whether the project has a window tab. Reactive.
    pub(crate) fn is_open(&self, path: &Path) -> bool {
        self.open.with(|open| open.iter().any(|of| of.path == path))
    }

    // -- the threads ---------------------------------------------------------

    /// What is known about a thread of the project at `path`.
    pub(crate) fn thread(&self, path: &Path, id: &SessionId) -> Option<ThreadInfo> {
        Effect::untrack(|| self.threads.info(path, id))
    }

    /// The state of the thread of the project that needs the user most. Reactive.
    pub fn state(&self, path: &Path) -> ThreadState {
        self.threads.state(path)
    }

    /// The panel that can do something with the threads of the project at `path`: its own, or
    /// any with a bridge, that of `tab` if none runs yet.
    pub(crate) fn panel_for(
        &self,
        path: &Path,
        tab: Option<WindowTabId>,
    ) -> Option<AgentPanelData> {
        self.open.with_untracked(|open| {
            let with_bridge = || open.iter().filter(|of| of.agent.has_bridge());
            open.iter()
                .find(|of| of.path == path)
                .or_else(|| with_bridge().find(|of| of.agent.bridge_runs()))
                .or_else(|| with_bridge().find(|of| Some(of.tab) == tab))
                .map(|of| of.agent.panel.clone())
        })
    }

    /// Lists the threads of all projects, or of those that were not listed yet. One bridge does
    /// it, that of `tab` if none runs yet, one project after another. Without `tab` none is
    /// started.
    pub(crate) fn list_threads(&self, tab: Option<WindowTabId>, anew: bool) {
        let lister = self.open.with_untracked(|open| {
            let with_bridge = || open.iter().filter(|of| of.agent.has_bridge());
            with_bridge()
                .find(|of| of.agent.bridge_runs())
                .or_else(|| with_bridge().find(|of| Some(of.tab) == tab))
                .cloned()
        });
        let Some(lister) = lister else {
            return;
        };
        let missing = self.missing.get_untracked();
        let mut paths: Vec<PathBuf> = self.list.with_untracked(|list| {
            let paths = list.iter().map(|of| of.path.clone());
            paths.filter(|path| !missing.contains(path)).collect()
        });
        // What the user looks at comes first.
        paths.sort_by_key(|path| *path != lister.path);
        let known = |path: &PathBuf| Effect::untrack(|| self.threads.project(path));
        if !anew {
            if paths.iter().any(|path| known(path).loading) {
                return;
            }
            paths.retain(|path| !known(path).listed);
        }
        lister.agent.panel.list_projects(VecDeque::from(paths));
    }

    /// Looks at everything anew, as the user asks: which folders are there and which threads
    /// they have, those started in a terminal too.
    pub(crate) fn refresh(&self, tab: WindowTabId) {
        self.look_for_folders(false);
        self.list_threads(Some(tab), true);
    }
}

/// The workspaces that were opened before there was a list, the last one first.
fn used_before(db: &LapceDb) -> Vec<ProjectInfo> {
    let recent = stored("the recent workspaces", db.recent_workspaces());
    let mut projects: Vec<ProjectInfo> = Vec::new();
    for path in recent
        .unwrap_or_default()
        .iter()
        .filter_map(|of| of.path.as_ref())
    {
        let path = project_folder(path);
        if !projects.iter().any(|project| project.path == path) {
            projects.push(ProjectInfo { path, folded: true });
        }
    }
    projects
}

/// Puts the project at `path` before or after the one at `to`.
fn move_project(list: &mut Vec<ProjectInfo>, path: &Path, to: &Path, after: bool) {
    let position = |list: &[ProjectInfo], path: &Path| {
        list.iter().position(|project| project.path == path)
    };
    if path == to || position(list, to).is_none() {
        return;
    }
    let Some(from) = position(list, path) else {
        return;
    };
    let project = list.remove(from);
    let to = position(list, to).map_or(list.len(), |to| to + usize::from(after));
    list.insert(to, project);
}

/// Takes the threads that were unread when Aigent ended, and stores each change of them.
fn keep_unread(cx: Scope, threads: &Threads, db: std::sync::Arc<LapceDb>) {
    let before = stored("the state of the agent's threads", db.get_agent_threads())
        .unwrap_or_default();
    let before: HashSet<_> = before.unread.into_iter().map(Into::into).collect();
    let unread = threads.unread();
    unread.set(before.clone());
    let before = Rc::new(RefCell::new(before));
    cx.create_effect(move |_| {
        let now = unread.get();
        let before = before.replace(now.clone());
        for id in now.symmetric_difference(&before) {
            db.save_agent_threads(AgentThreadsChange::Unread {
                id: id.to_string(),
                unread: now.contains(id),
            });
        }
    });
}

/// How a state is said.
pub fn state_name(state: ThreadState) -> &'static str {
    match state {
        ThreadState::Idle => "idle",
        ThreadState::Unread => "unread",
        ThreadState::Working => "working",
        ThreadState::Waiting => "waiting",
        ThreadState::Failed => "failed",
    }
}

/// The colour of a state, where it is shown.
pub fn state_color(config: &LapceConfig, state: ThreadState) -> Option<Color> {
    let color = match state {
        ThreadState::Idle => return None,
        ThreadState::Unread => LapceColor::SOURCE_CONTROL_ADDED,
        // It needs nothing from the user.
        ThreadState::Working => LapceColor::LAPCE_ICON_ACTIVE,
        ThreadState::Waiting => LapceColor::LAPCE_WARN,
        ThreadState::Failed => LapceColor::LAPCE_ERROR,
    };
    Some(config.color(color))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use app_types::session::ProjectInfo;

    use super::move_project;

    #[test]
    fn a_project_is_moved_before_or_after_another() {
        let moved = |path: &str, to: &str, after| {
            let mut list = ["/a", "/b", "/c"]
                .map(|path| ProjectInfo {
                    path: path.into(),
                    folded: false,
                })
                .to_vec();
            move_project(&mut list, Path::new(path), Path::new(to), after);
            let paths = list.iter().map(|of| of.path.display().to_string());
            paths.collect::<String>()
        };
        assert_eq!(moved("/a", "/c", false), "/b/a/c");
        assert_eq!(moved("/a", "/c", true), "/b/c/a");
        assert_eq!(moved("/c", "/a", false), "/c/a/b");
        assert_eq!(moved("/c", "/a", true), "/a/c/b");
        assert_eq!(moved("/b", "/b", true), "/a/b/c");
        assert_eq!(moved("/b", "/x", true), "/a/b/c", "it is not there");
        assert_eq!(moved("/x", "/b", true), "/a/b/c", "it is not there");
    }
}
