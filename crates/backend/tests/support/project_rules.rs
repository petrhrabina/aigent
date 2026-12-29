//! What holds of projects and worktrees over any backend: `mock_backend` and the real one run the same.
//! The workspace has a repository with a commit and no project of the names below.

use domain::{
    Backend, ErrorKind, NewProject, NewThread, NewWorktree, Place, ProfileId,
    Project, ProjectId, Thread, ThreadId, WorkspaceId, Worktree, main_thread, place,
};

fn main_profile() -> ProfileId {
    ProfileId::new("main")
}

pub fn create(
    backend: &dyn Backend,
    workspace: &WorkspaceId,
    name: &str,
) -> domain::Result<Project> {
    backend.create_project(&NewProject {
        workspace: workspace.clone(),
        name: name.to_string(),
        description: " Goods that came back ".into(),
    })
}

pub fn add(
    backend: &dyn Backend,
    project: &ProjectId,
    branch: &str,
) -> domain::Result<Worktree> {
    backend.add_worktree(&NewWorktree {
        project: project.clone(),
        branch: branch.to_string(),
        from: None,
        folder: None,
    })
}

fn threads(backend: &dyn Backend, workspace: &WorkspaceId) -> Vec<Thread> {
    let listing = backend.threads(workspace, &main_profile()).unwrap();
    assert_eq!(listing.problems, []);
    listing.items
}

fn worktrees(backend: &dyn Backend, workspace: &WorkspaceId) -> Vec<Worktree> {
    backend.worktrees(workspace).unwrap().items
}

fn place_of(
    backend: &dyn Backend,
    workspace: &WorkspaceId,
    thread: &ThreadId,
) -> Place {
    let threads = threads(backend, workspace);
    let thread = threads.iter().find(|it| it.id == *thread);
    let thread = thread.expect("the thread is in the list");
    place(thread, &worktrees(backend, workspace))
}

fn is_refused<T: std::fmt::Debug>(result: domain::Result<T>) {
    assert_eq!(result.unwrap_err().kind, ErrorKind::Refused);
}

pub fn projects_are_named_described_and_archived(
    backend: &dyn Backend,
    workspace: &WorkspaceId,
) {
    is_refused(create(backend, workspace, "  "));
    let project = create(backend, workspace, " Returns ").unwrap();
    assert_eq!(project.name, "Returns");
    assert_eq!(project.description, "Goods that came back");
    is_refused(create(backend, workspace, "RETURNS"));
    let other = create(backend, workspace, "Discounts").unwrap();
    is_refused(backend.rename_project(&other.id, "returns"));
    is_refused(backend.rename_project(&other.id, " "));

    backend.rename_project(&project.id, " returns ").unwrap();
    backend.describe_project(&project.id, " All ").unwrap();
    backend.set_project_archived(&project.id, true).unwrap();
    let known = || {
        let projects = backend.projects(workspace).unwrap().items;
        projects.into_iter().find(|it| it.id == project.id).unwrap()
    };
    let expected = Project {
        name: "returns".into(),
        description: "All".into(),
        archived: true,
        ..project.clone()
    };
    assert_eq!(known(), expected);
    backend.set_project_archived(&project.id, false).unwrap();
    assert!(!known().archived);

    let nobody = ProjectId::new("nobody");
    let missing = backend.rename_project(&nobody, "a").unwrap_err();
    assert_eq!(missing.kind, ErrorKind::NotFound);
}

pub fn a_worktree_has_one_main_thread_which_survives_it(
    backend: &dyn Backend,
    workspace: &WorkspaceId,
) {
    let project = create(backend, workspace, "Returns").unwrap().id;
    is_refused(add(backend, &project, "with space"));
    is_refused(add(backend, &project, " "));
    let worktree = add(backend, &project, "returns").unwrap();
    assert_eq!(worktree.project.as_ref(), Some(&project));
    assert_eq!(worktree.branch, "returns");
    assert!(worktrees(backend, workspace).contains(&worktree));
    is_refused(add(backend, &project, "returns"));

    let main = main_profile();
    let thread = backend.worktree_thread(&worktree.id, &main).unwrap();
    assert_eq!(thread.cwd, worktree.cwd);
    // Something is written there, so that it is more than a click.
    backend.set_draft(&thread.id, "Later").unwrap();
    let again = backend.worktree_thread(&worktree.id, &main).unwrap();
    assert_eq!(again.id, thread.id);
    let all = threads(backend, workspace);
    let known = main_thread(&worktree, &all).unwrap();
    assert_eq!(known.id, thread.id);
    let inside = Place::Worktree(Some(project.clone()), worktree.id.clone());
    assert_eq!(place_of(backend, workspace, &thread.id), inside);

    // The threads follow the worktree.
    backend.assign_worktree(&worktree.id, None).unwrap();
    let loose = Place::Worktree(None, worktree.id.clone());
    assert_eq!(place_of(backend, workspace, &thread.id), loose);
    backend
        .assign_worktree(&worktree.id, Some(&project))
        .unwrap();

    let loss = backend.worktree_loss(&worktree.id).unwrap();
    backend.remove_worktree(&worktree.id, &loss, true).unwrap();
    assert!(!worktrees(backend, workspace).contains(&worktree));
    let left = Place::Project(project);
    assert_eq!(place_of(backend, workspace, &thread.id), left);
    let gone = backend.worktree_thread(&worktree.id, &main).unwrap_err();
    assert_eq!(gone.kind, ErrorKind::NotFound);
}

pub fn a_new_thread_moves_only_inside_its_workspace(
    backend: &dyn Backend,
    workspace: &WorkspaceId,
    other: &WorkspaceId,
) {
    let new = NewThread {
        workspace: workspace.clone(),
        profile: main_profile(),
    };
    let thread = backend.create_thread(&new).unwrap().id;
    let place = || place_of(backend, workspace, &thread);
    assert_eq!(place(), Place::Workspace);
    let project = create(backend, workspace, "Returns").unwrap().id;
    backend.assign_thread(&thread, Some(&project)).unwrap();
    assert_eq!(place(), Place::Project(project));
    let elsewhere = create(backend, other, "Returns").unwrap().id;
    is_refused(backend.assign_thread(&thread, Some(&elsewhere)));
    backend.assign_thread(&thread, None).unwrap();
    assert_eq!(place(), Place::Workspace);
}
