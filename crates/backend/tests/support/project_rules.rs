//! What holds of projects, worktrees and the threads in them over any backend: `mock_backend` and the real
//! one run the same. The workspace has a repository with a commit and no project of the names below.

use domain::{
    Backend, ErrorKind, NewThread, Place, ProfileId, Thread, ThreadId, main_thread,
    place,
};
use project::{Project, ProjectId};
use workspace::Workspace;
use worktree::{New, Worktree};

/// The parts over one world.
#[derive(Clone, Copy)]
pub struct World<'a> {
    pub backend: &'a dyn Backend,
    pub projects: &'a dyn project::Store,
    pub worktrees: &'a dyn worktree::Store,
    pub workspace: &'a Workspace,
}

fn main_profile() -> ProfileId {
    ProfileId::new("main")
}

pub fn add(
    worktrees: &dyn worktree::Store,
    project: &ProjectId,
    branch: &str,
) -> Result<Worktree, worktree::Error> {
    worktrees.add(&New {
        project: project.clone(),
        branch: branch.to_string(),
        from: None,
        folder: None,
    })
}

impl World<'_> {
    fn create(&self, name: &str) -> Result<Project, project::Error> {
        let about = " Goods that came back ";
        self.projects.add(&self.workspace.cwd, name, about)
    }

    fn threads(&self) -> Vec<Thread> {
        let id = &self.workspace.id;
        let listing = self.backend.threads(id, &main_profile()).unwrap();
        assert_eq!(listing.problems, []);
        listing.items
    }

    fn worktrees(&self) -> Vec<Worktree> {
        self.worktrees.list(&self.workspace.cwd).unwrap()
    }

    fn place_of(&self, thread: &ThreadId) -> Place {
        let threads = self.threads();
        let thread = threads.iter().find(|it| it.id == *thread);
        let thread = thread.expect("the thread is in the list");
        place(thread, &self.worktrees())
    }

    fn thread_of(&self, worktree: &Worktree) -> domain::Result<Thread> {
        let id = &self.workspace.id;
        self.backend
            .worktree_thread(id, &worktree.id, &main_profile())
    }
}

fn is_refused<T: std::fmt::Debug, E: diagnostics::Failure>(result: Result<T, E>) {
    let error = result.unwrap_err();
    assert!(error.is_refusal(), "{error}");
}

pub fn projects_are_named_described_and_archived(world: World) {
    let projects = world.projects;
    is_refused(world.create("  "));
    let project = world.create(" Returns ").unwrap();
    assert_eq!(project.name, "Returns");
    assert_eq!(project.description, "Goods that came back");
    is_refused(world.create("RETURNS"));
    let other = world.create("Discounts").unwrap();
    is_refused(projects.rename(&other.id, "returns"));
    is_refused(projects.rename(&other.id, " "));

    projects.rename(&project.id, " returns ").unwrap();
    projects.describe(&project.id, " All ").unwrap();
    projects.set_archived(&project.id, true).unwrap();
    let known = || {
        let all = projects.list(&world.workspace.cwd).unwrap();
        all.into_iter().find(|it| it.id == project.id).unwrap()
    };
    let expected = Project {
        name: "returns".into(),
        description: "All".into(),
        archived: true,
        ..project.clone()
    };
    assert_eq!(known(), expected);
    projects.set_archived(&project.id, false).unwrap();
    assert!(!known().archived);

    let nobody = ProjectId::new("nobody");
    let missing = projects.rename(&nobody, "a").unwrap_err();
    assert!(matches!(missing, project::Error::Unknown(_)), "{missing}");
}

pub fn a_worktree_has_one_main_thread_which_survives_it(world: World) {
    let (worktrees, main) = (world.worktrees, &world.workspace.cwd);
    let project = world.create("Returns").unwrap().id;
    is_refused(add(worktrees, &project, "with space"));
    is_refused(add(worktrees, &project, " "));
    let worktree = add(worktrees, &project, "returns").unwrap();
    assert_eq!(worktree.project.as_ref(), Some(&project));
    assert_eq!(worktree.branch, "returns");
    assert!(world.worktrees().contains(&worktree));
    is_refused(add(worktrees, &project, "returns"));

    let thread = world.thread_of(&worktree).unwrap();
    assert_eq!(thread.cwd, worktree.cwd);
    // Something is written there, so that it is more than a click.
    world.backend.set_draft(&thread.id, "Later").unwrap();
    assert_eq!(world.thread_of(&worktree).unwrap().id, thread.id);
    let all = world.threads();
    let known = main_thread(&worktree, &all).unwrap();
    assert_eq!(known.id, thread.id);
    let inside = Place::Worktree(Some(project.clone()), worktree.id.clone());
    assert_eq!(world.place_of(&thread.id), inside);

    // The threads follow the worktree.
    worktrees.assign(main, &worktree.id, None).unwrap();
    let loose = Place::Worktree(None, worktree.id.clone());
    assert_eq!(world.place_of(&thread.id), loose);
    let back = worktrees.assign(main, &worktree.id, Some(&project));
    back.unwrap();

    let loss = worktrees.loss(main, &worktree.id).unwrap();
    worktrees.remove(main, &worktree.id, &loss, true).unwrap();
    assert!(!world.worktrees().contains(&worktree));
    assert_eq!(world.place_of(&thread.id), Place::Project(project));
    let gone = world.thread_of(&worktree).unwrap_err();
    assert_eq!(gone.kind, ErrorKind::NotFound);
}

pub fn a_new_thread_moves_only_inside_its_workspace(
    world: World,
    other: &Workspace,
) {
    let new = NewThread {
        workspace: world.workspace.id.clone(),
        profile: main_profile(),
    };
    let thread = world.backend.create_thread(&new).unwrap().id;
    let place = || world.place_of(&thread);
    assert_eq!(place(), Place::Workspace);
    let project = world.create("Returns").unwrap().id;
    let assign =
        |to: Option<ProjectId>| world.backend.assign_thread(&thread, to.as_ref());
    assign(Some(project.clone())).unwrap();
    assert_eq!(place(), Place::Project(project));
    let elsewhere = World {
        workspace: other,
        ..world
    };
    let elsewhere = elsewhere.create("Returns").unwrap().id;
    is_refused(assign(Some(elsewhere)));
    assign(None).unwrap();
    assert_eq!(place(), Place::Workspace);
}
