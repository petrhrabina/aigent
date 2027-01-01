//! What the window decides about projects and worktrees.

use std::path::{Path, PathBuf};
use thread::{ThreadId, Threads};

use diagnostics::Call;
use gpui_kit::{App, AppContext as _, Context, Entity, Task};
use loadable::Loadable;
use page::{Page, Scope};
use project::{Project, ProjectId, Projects};
use workspace::{Workspace, WorkspaceId, Workspaces};
use worktree::{New, Worktree, WorktreeId, Worktrees};

use crate::data::{Agreed, Leaving, RemovedWorktree, View};
use crate::{NoticeLevel, WindowState, update};

/// The page that is the first in the tree of this scope. A folder is there only with some page in it.
fn first_page(
    source: &dyn page::Source,
    scope: &Scope,
) -> Result<Option<Page>, page::Error> {
    let mut folder = String::new();
    loop {
        match source.folder(scope, &folder)?.into_iter().next() {
            Some(first) if first.is_folder => folder = first.id,
            first => return Ok(first),
        }
    }
}

impl WindowState {
    /// Draws the projects and shows one that the user has made.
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
                if workspace.is_some_and(|it| it.main == project.main) {
                    this.show_new_project(project.id.clone(), cx);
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
            worktree::Event::Listed => this.look_at_worktrees(cx),
            // The threads of one that is gone belong elsewhere now.
            worktree::Event::Changed => {
                this.forget_given_up();
                if let Some(threads) = &this.threads {
                    threads.update(cx, Threads::read_list);
                }
            }
            worktree::Event::Added { main, worktree } => {
                this.open_worktree(worktree.cwd.clone(), main.clone(), None, cx);
            }
            worktree::Event::Removed { cwd, had_files } => {
                // Its tab goes too. The user has agreed to all that is lost.
                let open = this.worktree_over(cwd, cx).map(|it| it.id.clone());
                if let Some(workspace) = open {
                    this.forget_workspace(workspace, cx);
                }
                let message = if *had_files {
                    "What was in its changed files is in the trash."
                } else {
                    "Its threads stay."
                };
                let title = "The worktree was deleted";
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
        let main = self.data.workspace.as_ref().map(|it| it.main.clone());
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

    /// The worktrees of the repository, open or not.
    #[must_use]
    pub fn worktrees<'a>(
        &self,
        cx: &'a App,
    ) -> &'a Loadable<Vec<Worktree>, worktree::Error> {
        self.worktrees.read(cx).list()
    }

    /// The title of the open page, it is on its tab.
    #[must_use]
    pub fn title(&self, cx: &App) -> String {
        match &self.view {
            View::Overview => "Overview".into(),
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
        let workspace = self.workspace.as_ref();
        let own = workspace.into_iter().flat_map(|it| [&it.cwd, &it.main]);
        let folders = worktrees.chain(own);
        let folders = folders.filter(|it| path.starts_with(it));
        let closest = folders.max_by_key(|it| it.components().count());
        let from = |folder: &Path| path.strip_prefix(folder).ok()?.to_str();
        match closest.and_then(|it| Some((it.clone(), from(it)?.to_string()))) {
            Some(place) => place,
            None => (cwd.to_path_buf(), path.to_string_lossy().into_owned()),
        }
    }

    /// The project of the workspace with this id.
    #[must_use]
    pub fn find_project<'a>(
        &self,
        id: &ProjectId,
        cx: &'a App,
    ) -> Option<&'a Project> {
        self.projects(cx).items().iter().find(|it| it.id == *id)
    }

    /// The worktree of the workspace with this id.
    #[must_use]
    pub fn find_worktree<'a>(
        &self,
        id: &WorktreeId,
        cx: &'a App,
    ) -> Option<&'a Worktree> {
        self.worktrees(cx).items().iter().find(|it| it.id == *id)
    }

    // Projects

    /// Unfolds it in the tree and opens its first page, when it has any.
    fn show_new_project(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        self.show_project(project.clone(), cx);
        let Some(pages) = &self.pages else { return };
        let source = pages.read(cx).source();
        let scope = Scope::Project(project);
        let of_project = scope.clone();
        let finding = cx.background_spawn(async move {
            Call::new("page", "first_page", &format!("{scope:?}"))
                .observe(|| first_page(source.as_ref(), &scope))
        });
        let here = self.data.location.clone();
        cx.spawn(async move |this, cx| {
            let found = finding.await;
            update(&this, cx, |this, cx| match found {
                // The user can have gone elsewhere meanwhile.
                Ok(Some(page)) if this.data.location == here => {
                    this.open_page(of_project, page, cx);
                }
                Ok(_) => {}
                Err(error) => {
                    let title = "The page of the project cannot be shown";
                    this.report(title, &error, cx);
                }
            });
        })
        .detach();
    }

    /// Loads the projects again after they have failed.
    pub fn retry_projects(&mut self, cx: &mut Context<Self>) {
        self.projects.update(cx, Projects::retry);
    }

    /// Adds a project. The name must not be taken in the workspace.
    pub fn create_project(
        &mut self,
        name: String,
        description: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), project::Error>> {
        self.projects
            .update(cx, |it, cx| it.add(name, description, cx))
    }

    /// Gives it another name, which must not be taken either.
    pub fn rename_project(
        &mut self,
        project: ProjectId,
        name: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), project::Error>> {
        self.projects
            .update(cx, |it, cx| it.rename(project, name, cx))
    }

    /// Puts the project away, or takes it back.
    pub fn set_project_archived(
        &mut self,
        project: ProjectId,
        is_archived: bool,
        cx: &mut Context<Self>,
    ) {
        self.projects
            .update(cx, |it, cx| it.set_archived(project, is_archived, cx));
    }

    /// Changes the text about the project.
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

    /// Loads the worktrees again after they have failed.
    pub fn retry_worktrees(&mut self, cx: &mut Context<Self>) {
        self.worktrees.update(cx, Worktrees::retry);
    }

    /// Whether the workspace is in a repository of git, so that it can have worktrees.
    #[must_use]
    pub fn offers_worktrees(&self, cx: &App) -> bool {
        self.offers_changes()
            && self.git_status(cx).is_some_and(|it| it.branch.is_some())
    }

    /// Makes a worktree of the repository in sight and opens it as a workspace. It takes as long as the hooks of
    /// the repository do, the rest of the window works meanwhile.
    pub fn add_worktree(
        &mut self,
        branch: String,
        from: Option<String>,
        folder: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), worktree::Error>> {
        let Some(workspace) = &self.data.workspace else {
            self.nothing_selected(cx);
            return Task::ready(Ok(()));
        };
        let main = workspace.main.clone();
        let new = New {
            main,
            branch,
            from,
            folder,
        };
        self.worktrees.update(cx, |it, cx| it.add(new, cx))
    }

    /// The worktrees of the repository that are not open.
    #[must_use]
    pub fn closed_worktrees<'a>(&self, cx: &'a App) -> Vec<&'a Worktree> {
        let open = self.workspaces(cx).items();
        let worktrees = self.worktrees(cx).items().iter().filter(|worktree| {
            !worktree.missing && open.iter().all(|it| it.cwd != worktree.cwd)
        });
        worktrees.collect()
    }

    /// The open worktree with this folder.
    fn worktree_over<'a>(&self, cwd: &Path, cx: &'a App) -> Option<&'a Workspace> {
        let mut open = self.workspaces(cx).items().iter();
        open.find(|it| it.is_worktree() && it.cwd == cwd)
    }

    /// Opens a worktree of the repository over `main` as a workspace, or goes to it. With a thread it shows
    /// that there.
    pub fn open_worktree(
        &mut self,
        cwd: PathBuf,
        main: PathBuf,
        thread: Option<ThreadId>,
        cx: &mut Context<Self>,
    ) {
        self.opening = Some((cwd.clone(), thread));
        self.workspaces
            .update(cx, |it, cx| it.open_worktree(cwd, main, cx));
    }

    /// The worktrees of the repository are known anew. When the folder of an open one has gone or come, its
    /// workspace has to know.
    fn look_at_worktrees(&mut self, cx: &mut Context<Self>) {
        let Some(shown) = &self.data.workspace else {
            return;
        };
        let Some(worktrees) = self.worktrees(cx).ready() else {
            return;
        };
        let is_there = |cwd: &Path| {
            let mut worktrees = worktrees.iter();
            worktrees.any(|it| it.cwd == cwd && !it.missing)
        };
        let mut open = self.workspaces(cx).items().iter();
        let is_old = open.any(|it| {
            it.is_worktree()
                && it.main == shown.main
                && it.missing == is_there(&it.cwd)
        });
        if is_old {
            self.workspaces.update(cx, Workspaces::look);
        }
    }

    /// Whether the worktree of this workspace is being deleted.
    #[must_use]
    pub fn is_deleted(&self, workspace: &Workspace, cx: &App) -> bool {
        workspace.is_worktree() && {
            let id = WorktreeId::new(workspace.cwd.to_string_lossy());
            self.worktrees.read(cx).is_removed(&id)
        }
    }

    /// Asks the user with what would be lost, and then deletes the worktree with its folder and closes its
    /// workspace.
    pub fn delete_worktree(
        &mut self,
        workspace: &WorkspaceId,
        cx: &mut Context<Self>,
    ) {
        self.note("delete worktree", workspace);
        let mut open = self.workspaces(cx).items().iter();
        let found = open.find(|it| it.id == *workspace && it.is_worktree());
        if let Some(workspace) = found.cloned()
            && !self.is_deleted(&workspace, cx)
        {
            let agreed = None;
            let removed = RemovedWorktree { workspace, agreed };
            self.leave(Leaving::RemovedWorktree(removed.into()), cx);
        }
    }

    /// The user has agreed. The tools leave it first, so that nothing starts there again.
    pub(crate) fn remove_worktree(
        &mut self,
        removed: RemovedWorktree,
        cx: &mut Context<Self>,
    ) {
        let RemovedWorktree { workspace, agreed } = removed;
        let Some(agreed) = agreed else {
            tracing::error!("a worktree is not removed before the user is asked");
            return;
        };
        let Agreed {
            worktree,
            loss,
            with_branch,
        } = agreed;
        for desk in self.data.desks_mut() {
            desk.forget_worktree(&worktree);
        }
        if self.data.is_of(&workspace.id) {
            let mut all = self.workspaces(cx).items().iter();
            let main = all.find(|it| it.id == *workspace.owner()).cloned();
            if let Some(main) = main {
                self.show_workspace(main, cx);
            }
        }
        let main = workspace.main;
        self.worktrees.update(cx, |it, cx| {
            it.remove(main, &worktree, loss, with_branch, cx);
        });
    }
}
