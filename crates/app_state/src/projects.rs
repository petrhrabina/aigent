//! What the window decides about projects and worktrees, and where the threads are among them.

use std::path::{Path, PathBuf};

use domain::{BackendError, Place, Thread, ThreadId, ThreadStatus, place};
use gpui_kit::{App, Context, Entity, Task};
use loadable::Loadable;
use project::{Project, ProjectId, Projects};
use worktree::{New, Worktree, WorktreeId, Worktrees};

use crate::data::{Leaving, RemovedWorktree, View};
use crate::loading::Slot;
use crate::{AppState, NoticeLevel};

impl AppState {
    /// Draws the projects and enters one that the user has made.
    pub(crate) fn follow_projects(
        projects: &Entity<Projects>,
        cx: &mut Context<Self>,
    ) {
        cx.observe(projects, |this, _, cx| this.changed(cx))
            .detach();
        cx.subscribe(projects, |this, _, event, cx| match event {
            project::Event::Added(project) => {
                // The user could have switched the workspace meanwhile.
                let workspace = this.data.workspace.as_ref();
                if workspace.is_some_and(|it| it.cwd == project.main) {
                    this.enter_project(project.id.clone(), cx);
                }
            }
            project::Event::Failed { what, error } => this.report(what, error, cx),
        })
        .detach();
    }

    /// Draws the worktrees, and moves the tools and the threads by them.
    pub(crate) fn follow_worktrees(
        worktrees: &Entity<Worktrees>,
        cx: &mut Context<Self>,
    ) {
        cx.observe(worktrees, |this, _, cx| this.changed(cx))
            .detach();
        cx.subscribe(worktrees, |this, _, event, cx| match event {
            worktree::Event::Listed => this.keep_root(cx),
            // The threads of one that is gone belong elsewhere now.
            worktree::Event::Changed => {
                this.forget_given_up();
                this.reload(Slot::Threads, cx);
            }
            worktree::Event::Removed { had_files } => {
                let message = if *had_files {
                    "What was in its changed files is in the trash."
                } else {
                    "Its threads stay."
                };
                let title = "The worktree was removed";
                Self::show(NoticeLevel::Success, title, message.into(), cx);
            }
            worktree::Event::Failed { what, error } => {
                this.report(what, error, cx);
            }
        })
        .detach();
    }

    /// The window shows another workspace.
    pub(crate) fn show_projects(&mut self, cx: &mut Context<Self>) {
        let main = self.data.workspace.as_ref().map(|it| it.cwd.clone());
        self.projects.update(cx, |it, cx| it.show(main.clone(), cx));
        self.worktrees.update(cx, |it, cx| it.show(main, cx));
    }

    // What there is

    /// The projects of the workspace, the archived ones too.
    #[must_use]
    pub fn projects<'a>(
        &self,
        cx: &'a App,
    ) -> &'a Loadable<Vec<Project>, project::Error> {
        self.projects.read(cx).list()
    }

    /// The worktrees of all projects, and those in none.
    #[must_use]
    pub fn worktrees<'a>(
        &self,
        cx: &'a App,
    ) -> &'a Loadable<Vec<Worktree>, worktree::Error> {
        self.worktrees.read(cx).list()
    }

    /// Whether the removal of the worktree is under way.
    #[must_use]
    pub fn is_removed(&self, worktree: &WorktreeId, cx: &App) -> bool {
        self.worktrees.read(cx).is_removed(worktree)
    }

    /// The title of the open page, it is on its tab.
    #[must_use]
    pub fn title(&self, cx: &App) -> String {
        match &self.view {
            View::Overview => "Overview".into(),
            View::Project => self
                .current_project(cx)
                .map_or_else(|| "Project".into(), |project| project.name.clone()),
            View::Page { title, .. } => {
                match self.page(cx).and_then(Loadable::ready) {
                    Some(page) => page.title.clone(),
                    None => title.clone(),
                }
            }
            View::Workflow(id) => self
                .find_workflow(id, cx)
                .map(|it| it.name.clone())
                // One that was removed is known only by its runs.
                .or_else(|| self.shown_run(cx).map(|it| it.workflow.name.clone()))
                .unwrap_or_else(|| "Workflow".into()),
            View::Problems => "Problems".into(),
            View::Settings => "Settings".into(),
        }
    }

    /// The folder of the file, and its path from there: the closest one of the workspace and its worktrees.
    /// A file outside of them has its whole path. `cwd` is the folder of the thread.
    pub(crate) fn place_of_file(
        &self,
        cwd: &Path,
        path: &Path,
        cx: &App,
    ) -> (PathBuf, String) {
        let path = cwd.join(path);
        let worktrees = self.worktrees(cx).items().iter();
        let worktrees = worktrees.filter(|it| !it.missing).map(|it| &it.cwd);
        let folders = worktrees.chain(self.workspace.as_ref().map(|it| &it.cwd));
        let folders = folders.filter(|it| path.starts_with(it));
        let closest = folders.max_by_key(|it| it.components().count());
        let from = |folder: &Path| path.strip_prefix(folder).ok()?.to_str();
        match closest.and_then(|it| Some((it.clone(), from(it)?.to_string()))) {
            Some(place) => place,
            None => (cwd.to_path_buf(), path.to_string_lossy().into_owned()),
        }
    }

    #[must_use]
    pub fn current_project<'a>(&self, cx: &'a App) -> Option<&'a Project> {
        self.find_project(self.data.project.as_ref()?, cx)
    }

    #[must_use]
    pub fn find_project<'a>(
        &self,
        id: &ProjectId,
        cx: &'a App,
    ) -> Option<&'a Project> {
        self.projects(cx).items().iter().find(|it| it.id == *id)
    }

    #[must_use]
    pub fn find_worktree<'a>(
        &self,
        id: &WorktreeId,
        cx: &'a App,
    ) -> Option<&'a Worktree> {
        self.worktrees(cx).items().iter().find(|it| it.id == *id)
    }

    #[must_use]
    pub fn worktrees_of<'a>(
        &self,
        project: &ProjectId,
        cx: &'a App,
    ) -> Vec<&'a Worktree> {
        let worktrees = self.worktrees(cx).items().iter();
        worktrees
            .filter(|it| it.project.as_ref() == Some(project))
            .collect()
    }

    /// The worktrees that nobody has put in a project.
    #[must_use]
    pub fn loose_worktrees<'a>(&self, cx: &'a App) -> Vec<&'a Worktree> {
        let worktrees = self.worktrees(cx).items().iter();
        worktrees.filter(|it| it.project.is_none()).collect()
    }

    /// The threads and their places. Without the worktrees a place would be wrong, so it waits for
    /// both.
    #[must_use]
    pub fn placed_threads<'a>(
        &'a self,
        cx: &'a App,
    ) -> Loadable<Vec<(&'a Thread, Place)>, BackendError> {
        match (&self.data.threads, self.worktrees(cx)) {
            (Loadable::Failed(error), _) => Loadable::Failed(error.clone()),
            (_, Loadable::Failed(error)) => Loadable::Failed(error.clone().into()),
            (Loadable::Ready(threads), Loadable::Ready(worktrees)) => {
                Loadable::Ready(
                    threads
                        .iter()
                        .map(|thread| (thread, place(thread, worktrees)))
                        .collect(),
                )
            }
            _ => Loadable::Loading,
        }
    }

    /// The threads of a project that are not archived, those outside of its worktrees too.
    #[must_use]
    pub fn threads_of<'a>(
        &'a self,
        project: &ProjectId,
        cx: &'a App,
    ) -> Vec<(&'a Thread, Place)> {
        let Loadable::Ready(threads) = self.placed_threads(cx) else {
            return Vec::new();
        };
        threads
            .into_iter()
            .filter(|(thread, place)| {
                !thread.archived && place.project() == Some(project)
            })
            .collect()
    }

    /// The project a thread belongs to: by the folder, or else by the link.
    #[must_use]
    pub fn project_of<'a>(
        &self,
        thread: &Thread,
        cx: &'a App,
    ) -> Option<&'a Project> {
        let place = place(thread, self.worktrees(cx).items());
        self.find_project(place.project()?, cx)
    }

    /// The worktree whose main thread this is.
    #[must_use]
    pub fn worktree_of<'a>(
        &self,
        thread: &ThreadId,
        cx: &'a App,
    ) -> Option<&'a Worktree> {
        self.worktrees(cx).items().iter().find(|worktree| {
            self.main_thread_of(worktree)
                .is_some_and(|main| main.id == *thread)
        })
    }

    /// The threads of a project that are not archived and are the main one of no worktree: moved to
    /// the project, from removed worktrees, and older ones from the disk.
    #[must_use]
    pub fn other_threads_of<'a>(
        &'a self,
        project: &ProjectId,
        cx: &'a App,
    ) -> Vec<(&'a Thread, Place)> {
        let mut threads = self.threads_of(project, cx);
        threads.retain(|(thread, _)| self.worktree_of(&thread.id, cx).is_none());
        threads
    }

    /// How many threads of a project wait for the user.
    #[must_use]
    pub fn waiting_in(&self, project: &ProjectId, cx: &App) -> usize {
        self.threads_of(project, cx)
            .iter()
            .filter(|(thread, _)| thread.status == ThreadStatus::Waiting)
            .count()
    }

    // Projects

    pub fn retry_projects(&mut self, cx: &mut Context<Self>) {
        self.projects.update(cx, Projects::retry);
    }

    pub fn create_project(
        &mut self,
        name: String,
        description: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), project::Error>> {
        self.projects
            .update(cx, |it, cx| it.add(name, description, cx))
    }

    pub fn rename_project(
        &mut self,
        project: ProjectId,
        name: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), project::Error>> {
        self.projects
            .update(cx, |it, cx| it.rename(project, name, cx))
    }

    pub fn set_project_archived(
        &mut self,
        project: ProjectId,
        is_archived: bool,
        cx: &mut Context<Self>,
    ) {
        self.projects
            .update(cx, |it, cx| it.set_archived(project, is_archived, cx));
    }

    pub fn describe_project(
        &mut self,
        project: ProjectId,
        description: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), project::Error>> {
        self.projects
            .update(cx, |it, cx| it.describe(project, description, cx))
    }

    // Worktrees

    pub fn retry_worktrees(&mut self, cx: &mut Context<Self>) {
        self.worktrees.update(cx, Worktrees::retry);
    }

    /// It takes as long as the hooks of the repository do, the rest of the window works meanwhile.
    pub fn add_worktree(
        &mut self,
        new: New,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), worktree::Error>> {
        self.worktrees.update(cx, |it, cx| it.add(new, cx))
    }

    /// Puts a worktree in a project, `None` takes it out of its own. Its threads go with it.
    pub fn assign_worktree(
        &mut self,
        worktree: WorktreeId,
        project: Option<ProjectId>,
        cx: &mut Context<Self>,
    ) {
        self.worktrees
            .update(cx, |it, cx| it.assign(worktree, project, cx));
    }

    /// Asks the user with what would be lost, and then removes it.
    pub fn remove_worktree(
        &mut self,
        worktree: &WorktreeId,
        cx: &mut Context<Self>,
    ) {
        self.note("remove worktree", worktree);
        if self.is_removed(worktree, cx) {
            return;
        }
        if let Some(worktree) = self.find_worktree(worktree, cx).cloned() {
            let agreed = None;
            let removed = RemovedWorktree { worktree, agreed };
            self.leave(Leaving::RemovedWorktree(removed), cx);
        }
    }

    /// The user has agreed. The tools leave it first, so that nothing starts there again.
    pub(crate) fn delete_worktree(
        &mut self,
        removed: RemovedWorktree,
        cx: &mut Context<Self>,
    ) {
        let Some((loss, with_branch)) = removed.agreed else {
            tracing::error!("a worktree is not removed before the user is asked");
            return;
        };
        let id = removed.worktree.id;
        if self.data.run_worktree.as_ref() == Some(&id) {
            self.data.run_worktree = None;
        }
        if self.data.root.as_ref() == Some(&id) {
            self.set_root(None, cx);
        }
        self.worktrees
            .update(cx, |it, cx| it.remove(&id, loss, with_branch, cx));
    }
}
