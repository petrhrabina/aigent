//! Projects and worktrees over a real repository, with the program `git` next to the backend as in a
//! terminal. Claude Code is played by `StandInClaude`, no conversation of the person is read.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[path = "support/conversations.rs"]
mod conversations;
#[path = "support/project_rules.rs"]
mod project_rules;
#[path = "support/stand_in.rs"]
mod stand_in;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use backend::LocalBackend;
use conversations::{Conversations, Said, uuid};
use domain::{
    Backend, BackendEvent, ErrorKind, Feature, NewRun, NewWorktree, Place,
    ProfileId, ProjectId, Thread, ThreadId, ThreadStatus, WorkspaceId, Worktree,
    WorktreeLoss, place,
};
use project_rules::{add, create};
use stand_in::StandIn;
use store::Store;

/// Far more than it takes on a busy computer.
const LIMIT: Duration = Duration::from_secs(30);

/// A home folder, a repository `app` that is a workspace, and a place next to it.
struct World {
    root: PathBuf,
    claude: StandIn,
    stored: Conversations,
    _folder: tempfile::TempDir,
}

struct Test {
    backend: LocalBackend,
    workspace: WorkspaceId,
    main: PathBuf,
    events: mpsc::Receiver<BackendEvent>,
}

/// What git says in a terminal, without the settings of the person and of the hook that runs the tests.
fn git(folder: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(arguments)
        .output()
        .unwrap();
    assert!(output.status.success(), "{arguments:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

impl World {
    fn new() -> Self {
        #[expect(
            unsafe_code,
            reason = "std has no safe way to change the environment of its process, which the code under test reads. nextest gives each test a process of its own"
        )]
        // SAFETY: nextest gives each test a process of its own, and nothing else runs in it yet.
        unsafe {
            std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
            std::env::set_var("GIT_CONFIG_SYSTEM", "/dev/null");
        }
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        paths::Directory::set_home(&root.join("home")).unwrap();
        for name in ["app", "other"] {
            let main = root.join(name);
            fs::create_dir(&main).unwrap();
            fs::write(main.join("a.txt"), "a").unwrap();
            git(&main, &["init", "--quiet", "--initial-branch=main"]);
            git(&main, &["add", "."]);
            git(&main, &["commit", "--quiet", "--message=first"]);
        }
        Self {
            claude: StandIn::new(root.join("bin")),
            stored: Conversations::new(root.join("claude")),
            root,
            _folder: folder,
        }
    }

    fn open(&self) -> Test {
        let path = paths::Directory::database_path().unwrap();
        let backend = LocalBackend::new(Store::open(&path).unwrap())
            .with_claude(self.claude.settings(self.stored.folder()))
            .unwrap();
        self.over(backend)
    }

    fn over(&self, backend: LocalBackend) -> Test {
        let main = self.root.join("app");
        let mut known = backend.workspaces().unwrap().items.into_iter();
        let workspace = known.find(|it| it.cwd == main);
        let workspace =
            workspace.unwrap_or_else(|| backend.add_workspace(&main).unwrap());
        let (sender, events) = mpsc::channel();
        let heard = backend.events();
        thread::spawn(move || {
            for event in futures::executor::block_on_stream(heard) {
                if sender.send(event).is_err() {
                    return;
                }
            }
        });
        Test {
            backend,
            workspace: workspace.id,
            main,
            events,
        }
    }
}

impl Test {
    fn worktrees(&self) -> Vec<Worktree> {
        let listing = self.backend.worktrees(&self.workspace).unwrap();
        assert_eq!(listing.problems, []);
        listing.items
    }

    fn threads(&self) -> Vec<Thread> {
        let profile = ProfileId::new("main");
        let listing = self.backend.threads(&self.workspace, &profile).unwrap();
        listing.items
    }

    fn place(&self, thread: &ThreadId) -> Place {
        let threads = self.threads();
        let thread = threads.iter().find(|it| it.id == *thread).unwrap();
        place(thread, &self.worktrees())
    }

    fn project(&self, name: &str) -> ProjectId {
        create(&self.backend, &self.workspace, name).unwrap().id
    }

    fn wait_for_worktrees(&self) {
        let told = BackendEvent::WorktreesChanged {
            cwd: self.main.clone(),
        };
        while self.events.recv_timeout(LIMIT).unwrap() != told {}
    }

    fn status(&self, thread: &ThreadId) -> ThreadStatus {
        self.backend.thread(thread).unwrap().thread.status
    }
}

fn until(mut is_there: impl FnMut() -> bool) {
    let started = Instant::now();
    while !is_there() {
        assert!(started.elapsed() < LIMIT, "it did not come");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn projects_are_named_described_and_archived() {
    let world = World::new();
    let test = world.open();
    assert!(test.backend.offers(Feature::Projects));
    let (backend, workspace) = (&test.backend, &test.workspace);
    project_rules::projects_are_named_described_and_archived(backend, workspace);
}

#[test]
fn a_worktree_has_one_main_thread_which_survives_it() {
    let world = World::new();
    let test = world.open();
    project_rules::a_worktree_has_one_main_thread_which_survives_it(
        &test.backend,
        &test.workspace,
    );
}

#[test]
fn a_new_thread_moves_only_inside_its_workspace() {
    let world = World::new();
    let test = world.open();
    let other = test.backend.add_workspace(&world.root.join("other"));
    project_rules::a_new_thread_moves_only_inside_its_workspace(
        &test.backend,
        &test.workspace,
        &other.unwrap().id,
    );
}

#[test]
fn a_worktree_is_where_the_user_wants_it_and_git_knows_it() {
    let world = World::new();
    let test = world.open();
    let project = test.project("Invoices");
    let usual = add(&test.backend, &project, "feature/invoices").unwrap();
    let place = test.main.join(".claude/worktrees/feature-invoices");
    assert_eq!(usual.cwd, place);
    assert_eq!(usual.name, "feature/invoices");
    assert_eq!(fs::read_to_string(place.join("a.txt")).unwrap(), "a");
    // The main folder has no new files by it.
    assert_eq!(git(&test.main, &["status", "--porcelain"]), "");
    let listed = git(&test.main, &["worktree", "list"]);
    assert!(listed.contains(place.to_str().unwrap()), "{listed}");

    let new = |branch: &str, folder: &str| NewWorktree {
        project: project.clone(),
        branch: branch.into(),
        from: Some(" main ".into()),
        folder: Some(folder.into()),
    };
    let beside = test.backend.add_worktree(&new("beside", "../beside"));
    assert_eq!(beside.unwrap().cwd, world.root.join("beside"));
    // What git refuses leaves nothing behind, and its words are for the user.
    let taken = test.backend.add_worktree(&new("another", "../beside"));
    let taken = taken.unwrap_err();
    assert_eq!(taken.kind, ErrorKind::Refused);
    assert!(taken.message.contains("already exists"), "{taken}");
    assert_eq!(test.worktrees().len(), 2);
    let of_project = |it: &Worktree| it.project.as_ref() == Some(&project);
    assert!(test.worktrees().iter().all(of_project));
}

#[test]
fn a_worktree_of_a_terminal_comes_and_goes_by_itself() {
    let world = World::new();
    let theirs = world.root.join("theirs");
    let place = theirs.to_str().unwrap();
    let said = [Said::User("Fix it"), Said::Claude("Fixed")];
    world.stored.store(&theirs, &uuid(1), &said, Duration::ZERO);
    let (test, id) = (world.open(), ThreadId::new(uuid(1)));
    // The window works over the folder, so it is watched.
    test.backend.git_status(&test.main).unwrap();
    assert_eq!(test.worktrees(), []);

    git(&test.main, &["worktree", "add", "-b", "theirs", place]);
    test.wait_for_worktrees();
    let worktree = test.worktrees().remove(0);
    assert_eq!((&worktree.cwd, &worktree.project), (&theirs, &None));
    assert_eq!(test.place(&id), Place::Worktree(None, worktree.id.clone()));

    let project = test.project("Invoices");
    let assigned = test.backend.assign_worktree(&worktree.id, Some(&project));
    assigned.unwrap();
    let inside = Place::Worktree(Some(project.clone()), worktree.id);
    assert_eq!(test.place(&id), inside);

    // Nobody has asked Aigent, and the thread stays with the project all the same.
    git(&test.main, &["worktree", "remove", place]);
    until(|| test.worktrees().is_empty());
    test.wait_for_worktrees();
    assert_eq!(test.place(&id), Place::Project(project.clone()));

    // The user can say otherwise, and that holds after a restart.
    test.backend.assign_thread(&id, None).unwrap();
    assert_eq!(test.place(&id), Place::Workspace);
    drop(test);
    let test = world.open();
    assert_eq!(test.place(&id), Place::Workspace);
    test.backend.assign_thread(&id, Some(&project)).unwrap();
    drop(test);
    assert_eq!(world.open().place(&id), Place::Project(project));
}

#[test]
fn the_threads_of_a_worktree_in_no_project_stay_in_the_workspace() {
    let world = World::new();
    let theirs = world.root.join("theirs");
    let place = theirs.to_str().unwrap();
    git(
        &world.root.join("app"),
        &["worktree", "add", "-b", "theirs", place],
    );
    let said = [Said::User("Fix it"), Said::Claude("Fixed")];
    world.stored.store(&theirs, &uuid(1), &said, Duration::ZERO);
    let test = world.open();
    assert_eq!(test.threads().len(), 1);
    git(&test.main, &["worktree", "remove", place]);
    assert_eq!(test.place(&ThreadId::new(uuid(1))), Place::Workspace);
}

#[test]
fn work_in_a_worktree_is_not_removed_without_an_agreement() {
    let world = World::new();
    let test = world.open();
    let project = test.project("Invoices");
    let worktree = add(&test.backend, &project, "invoices").unwrap();
    let clean = test.backend.worktree_loss(&worktree.id).unwrap();
    let expected = WorktreeLoss {
        branch: Some("invoices".into()),
        ..WorktreeLoss::default()
    };
    assert_eq!(clean, expected);
    let new = worktree.cwd.join("new.txt");
    fs::write(&new, "new").unwrap();
    let remove = |agreed: &WorktreeLoss| {
        test.backend.remove_worktree(&worktree.id, agreed, false)
    };
    let refused = remove(&clean).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::Refused);
    assert_eq!(fs::read_to_string(&new).unwrap(), "new");
    assert_eq!(test.worktrees(), std::slice::from_ref(&worktree));

    let loss = test.backend.worktree_loss(&worktree.id).unwrap();
    assert_eq!(loss.files[0].path, "new.txt");
    remove(&loss).unwrap();
    assert!(!worktree.cwd.exists());
    assert_eq!(test.worktrees(), []);
    let branches = git(&test.main, &["branch", "--list", "invoices"]);
    assert_eq!(branches.trim(), "invoices");
}

#[test]
fn a_worktree_that_is_a_workspace_too_is_not_removed() {
    let world = World::new();
    let test = world.open();
    let project = test.project("Invoices");
    let worktree = add(&test.backend, &project, "invoices").unwrap();
    test.backend.add_workspace(&worktree.cwd).unwrap();
    let error = test.backend.worktree_loss(&worktree.id).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Refused);
    let agreed = WorktreeLoss {
        branch: Some("invoices".into()),
        ..WorktreeLoss::default()
    };
    let removed = test.backend.remove_worktree(&worktree.id, &agreed, true);
    assert_eq!(removed.unwrap_err().kind, ErrorKind::Refused);
    assert!(worktree.cwd.join("a.txt").exists());
}

#[test]
fn claude_runs_in_the_worktree_and_ends_with_it() {
    let world = World::new();
    let test = world.open();
    let project = test.project("Invoices");
    let worktree = add(&test.backend, &project, "invoices").unwrap();
    let main = ProfileId::new("main");
    let thread = test
        .backend
        .worktree_thread(&worktree.id, &main)
        .unwrap()
        .id;
    test.backend.watch_thread(Some(&thread));
    test.backend.send_message(&thread, "write Working").unwrap();
    until(|| test.status(&thread) == ThreadStatus::Working);
    let process = *world.claude.starts().last().unwrap();
    let folder = Command::new("lsof")
        .args(["-a", "-d", "cwd", "-Fn", "-p", &process.to_string()])
        .output()
        .unwrap();
    let folder = String::from_utf8(folder.stdout).unwrap();
    let cwd = worktree.cwd.to_str().unwrap();
    assert!(folder.contains(cwd), "{folder}");

    // One that must not go lets Claude work.
    let wrong = WorktreeLoss::default();
    let refused = test.backend.remove_worktree(&worktree.id, &wrong, false);
    assert_eq!(refused.unwrap_err().kind, ErrorKind::Refused);
    assert_eq!(test.status(&thread), ThreadStatus::Working);

    let loss = test.backend.worktree_loss(&worktree.id).unwrap();
    test.backend
        .remove_worktree(&worktree.id, &loss, false)
        .unwrap();
    assert_eq!(test.status(&thread), ThreadStatus::Idle);
    assert_eq!(test.place(&thread), Place::Project(project));
    until(|| {
        let asked = Command::new("kill")
            .args(["-0", &process.to_string()])
            .output();
        !asked.unwrap().status.success()
    });
    // There is nowhere to work any more.
    let error = test.backend.send_message(&thread, "Go on").unwrap_err();
    assert_eq!(error.kind, ErrorKind::Refused);
}

#[test]
fn a_workspace_that_comes_back_has_its_projects() {
    let world = World::new();
    let test = world.open();
    let project = test.project("Invoices");
    add(&test.backend, &project, "invoices").unwrap();
    test.backend.remove_workspace(&test.workspace).unwrap();
    let again = test.backend.add_workspace(&test.main).unwrap().id;
    let projects = test.backend.projects(&again).unwrap().items;
    assert_eq!(
        (projects[0].id.clone(), projects.len()),
        (project.clone(), 1)
    );
    assert_eq!(projects[0].workspace, again);
    let worktrees = test.backend.worktrees(&again).unwrap().items;
    assert_eq!(worktrees[0].project, Some(project));
}

#[test]
fn a_folder_without_git_has_projects_and_no_worktrees() {
    let world = World::new();
    let test = world.open();
    let plain = world.root.join("plain");
    fs::create_dir(&plain).unwrap();
    let workspace = test.backend.add_workspace(&plain).unwrap().id;
    let project = create(&test.backend, &workspace, "Notes").unwrap().id;
    assert_eq!(test.backend.worktrees(&workspace).unwrap().items, []);
    let error = add(&test.backend, &project, "notes").unwrap_err();
    assert_eq!(error.kind, ErrorKind::Refused);
    assert!(error.message.contains("in no git repository"), "{error}");
}

/// The proxy tells the first state of git that it finds, so another one tells it again.
#[test]
fn a_folder_that_nobody_needs_is_left_after_a_while() {
    let world = World::new();
    let path = paths::Directory::database_path().unwrap();
    let idle = Duration::from_millis(200);
    let backend = LocalBackend::new(Store::open(&path).unwrap());
    let test = world.over(backend.with_idle_folders(idle));
    let other = world.root.join("other");
    let look = |cwd: &Path| {
        while test.events.try_recv().is_ok() {}
        test.backend.git_status(cwd).unwrap();
        // It is sent before the answer, and comes over one more thread.
        let git = BackendEvent::GitChanged { cwd: cwd.into() };
        let wait = || test.events.recv_timeout(Duration::from_secs(1));
        std::iter::from_fn(|| wait().ok()).any(|event| event == git)
    };
    test.backend.watch_folders(std::slice::from_ref(&test.main));
    assert!(look(&test.main) && look(&other));
    thread::sleep(idle * 5);
    assert!(!look(&test.main), "the window works over it");
    assert!(look(&other), "another proxy has started");

    // An open document needs it.
    let document = test.backend.open_document(&other, "a.txt").unwrap();
    thread::sleep(idle * 5);
    assert!(!look(&other));
    drop(document);
    thread::sleep(idle * 5);
    assert!(look(&other));
}

#[test]
fn a_run_works_in_the_worktree_of_its_project() {
    let world = World::new();
    let test = world.open();
    let backend = test.backend.with_workflows().unwrap();
    let workspace = &test.workspace;
    let schemas = paths::Directory::schema_directory().unwrap();
    let schema =
        r#"{ "type": "object", "properties": { "title": { "type": "string" } } }"#;
    fs::write(schemas.join("page.json"), schema).unwrap();
    let definition = serde_json::json!({ "name": "Load", "steps": [{
        "id": "load", "brick": "fetch", "output": "page",
        "settings": { "url": "http://localhost:1/" }
    }] });
    let workflow = backend
        .save_workflow(workspace, None, None, &definition)
        .unwrap();
    let own = create(&backend, workspace, "Returns").unwrap().id;
    let other = create(&backend, workspace, "Prices").unwrap().id;
    let worktree = add(&backend, &own, "returns").unwrap();
    let start = |project: &ProjectId, worktree: Option<&Worktree>| {
        backend.start_run(&NewRun {
            workflow: workflow.clone(),
            project: project.clone(),
            worktree: worktree.map(|it| it.id.clone()),
            input: None,
            max_cost_usd: 0.0,
        })
    };
    let refused =
        |result: domain::Result<domain::RunId>| result.unwrap_err().message;

    let told = refused(start(&other, Some(&worktree)));
    assert_eq!(told, "The worktree belongs to another project");
    let elsewhere = backend.add_workspace(&world.root.join("other")).unwrap().id;
    let foreign = create(&backend, &elsewhere, "Elsewhere").unwrap().id;
    let told = refused(start(&foreign, None));
    assert_eq!(told, "The project belongs to another workspace");
    let run = start(&own, Some(&worktree)).unwrap();
    assert_eq!(
        backend.run(&run).unwrap().worktree,
        Some(worktree.id.clone())
    );
    until(|| backend.run(&run).unwrap().state != domain::State::Running);

    // The folder it would work in is that of the worktree.
    fs::remove_dir_all(&worktree.cwd).unwrap();
    let told = refused(start(&own, Some(&worktree)));
    assert!(told.contains(worktree.cwd.to_str().unwrap()), "{told}");
    backend.set_project_archived(&own, true).unwrap();
    assert_eq!(refused(start(&own, None)), "The project is archived");
}
