//! What holds of projects, worktrees and the threads in them in any world: `fake_world` and the real
//! one run the same. The workspace has a repository with a commit and no project of the names below.

use std::path::Path;

use project::{Project, ProjectId};
use thread::{Conversations, Place, ProfileId, Thread, ThreadId, home, place};
use workspace::{Workspace, WorkspaceId};
use worktree::{New, Worktree};

/// The parts over one world.
#[derive(Clone, Copy)]
pub struct World<'a> {
    pub talks: &'a dyn Conversations,
    pub projects: &'a dyn project::Store,
    pub worktrees: &'a dyn worktree::Store,
    pub workspaces: &'a dyn workspace::Store,
    pub workspace: &'a Workspace,
}

fn main_profile() -> ProfileId {
    ProfileId::new("main")
}

pub fn add(
    worktrees: &dyn worktree::Store,
    main: &Path,
    branch: &str,
) -> Result<Worktree, worktree::Error> {
    worktrees.add(&New {
        main: main.to_path_buf(),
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
        let listing = self.talks.threads(id, &main_profile()).unwrap();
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

    /// The workspace in whose tab the thread is.
    fn home_of(&self, thread: &Thread) -> WorkspaceId {
        let open = self.workspaces.list().unwrap();
        home(&thread.cwd, &self.workspace.id, &open).clone()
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

pub fn a_worktree_has_threads_of_its_own_which_survive_it(world: World) {
    let (worktrees, main) = (world.worktrees, &world.workspace.cwd);
    is_refused(add(worktrees, main, "with space"));
    is_refused(add(worktrees, main, " "));
    let worktree = add(worktrees, main, "returns").unwrap();
    assert_eq!(worktree.project, None);
    assert_eq!(worktree.branch, "returns");
    assert!(world.worktrees().contains(&worktree));
    is_refused(add(worktrees, main, "returns"));
    let main_of = |folder: &Path| worktrees.main_of(folder).unwrap();
    assert_eq!(main_of(&worktree.cwd).as_ref(), Some(main));
    assert_eq!(main_of(main), None);

    let open = world.workspaces.add_worktree(&worktree.cwd, main).unwrap();
    assert_eq!(open.owner(), &world.workspace.id);
    is_refused(world.workspaces.add_worktree(&worktree.cwd, main));
    let new = |of: &Workspace| world.talks.add(&of.id, &main_profile(), None);
    let (inside, outside) = (new(&open).unwrap(), new(world.workspace).unwrap());
    assert_eq!(inside.cwd, worktree.cwd);
    assert_eq!(&outside.cwd, main);
    for thread in [&inside, &outside] {
        // Something is written there, so that it is more than a click.
        world.talks.keep_draft(&thread.id, "Later").unwrap();
        assert!(world.threads().iter().any(|it| it.id == thread.id));
    }
    assert_eq!(world.home_of(&inside), open.id);
    assert_eq!(world.home_of(&outside), world.workspace.id);
    let place = Place::Worktree(None, worktree.id.clone());
    assert_eq!(world.place_of(&inside.id), place);

    // Its own tab does not hold it.
    let loss = worktrees.loss(main, &worktree.id).unwrap();
    worktrees.remove(main, &worktree.id, &loss, true).unwrap();
    assert!(!world.worktrees().contains(&worktree));
    let removed = world.workspaces.remove(&open.id).unwrap();
    assert_eq!(removed.len(), 1, "the repository stays");
    assert_eq!(world.home_of(&inside), world.workspace.id);
    assert_eq!(world.place_of(&inside.id), Place::Workspace);
}

pub fn a_new_thread_moves_only_inside_its_workspace(
    world: World,
    other: &Workspace,
) {
    let new = world.talks.add(&world.workspace.id, &main_profile(), None);
    let thread = new.unwrap().id;
    let place = || world.place_of(&thread);
    assert_eq!(place(), Place::Workspace);
    let project = world.create("Returns").unwrap().id;
    let assign = |to: Option<ProjectId>| world.talks.move_to(&thread, to.as_ref());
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
