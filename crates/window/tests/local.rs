//! Projects and worktrees over a real repository, with the program `git` next to the parts as in a
//! terminal. Claude Code is played by `StandInClaude`, no conversation of the person is read.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[path = "../../thread/tests/support/conversations.rs"]
mod conversations;
#[path = "support/project_rules.rs"]
mod project_rules;
#[path = "../../thread/tests/support/stand_in.rs"]
mod stand_in;

use document::{Copies, LocalCopies};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use ::thread::{
    Conversations as _, LocalConversations, Place, ProfileId, SendMode, Thread,
    ThreadId, ThreadStatus, place,
};
use conversations::{Said, Stored, uuid};
use db::Database;
use diagnostics::Failure as _;
use process::Environment;
use project::ProjectId;
use project::Store as _;
use project_rules::add;
use record::Owner;
use stand_in::StandIn;
use window::LocalParts;
use workflow::{Engine as _, NewRun, RunId, State};
use workspace::{Store as _, Workspace};
use worktree::Loss;
use worktree::Worktree;
use worktree::{New, Store as _};

/// Far more than it takes on a busy computer.
const LIMIT: Duration = Duration::from_secs(30);

/// A home folder, a repository `app` that is a workspace, and a place next to it.
struct World {
    root: PathBuf,
    claude: StandIn,
    stored: Stored,
    _folder: tempfile::TempDir,
}

struct Test {
    /// `None` when they have no Claude.
    talks: Option<Arc<LocalConversations>>,
    parts: LocalParts,
    workspace: Workspace,
    main: PathBuf,
}

/// What git says in a terminal, without the settings of the person and of the hook that runs the tests.
fn git(folder: &Path, arguments: &[&str]) -> String {
    let output = Environment::inherited()
        .command("git")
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
            clippy::disallowed_methods,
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
            stored: Stored::new(root.join("claude")),
            root,
            _folder: folder,
        }
    }

    fn open(&self) -> Test {
        let path = paths::Directory::database_path().unwrap();
        let parts = LocalParts::new(Database::open(&path).unwrap())
            .with_claude(self.claude.settings(self.stored.folder()))
            .unwrap();
        self.over(parts)
    }

    fn over(&self, parts: LocalParts) -> Test {
        let main = self.root.join("app");
        let mut known = parts.workspaces().list().unwrap().into_iter();
        let workspace = known.find(|it| it.cwd == main);
        let workspace =
            workspace.unwrap_or_else(|| parts.workspaces().add(&main).unwrap());
        Test {
            talks: parts.conversations(),
            parts,
            workspace,
            main,
        }
    }
}

impl Test {
    fn talks(&self) -> &LocalConversations {
        self.talks.as_ref().unwrap()
    }

    fn worktrees(&self) -> Vec<Worktree> {
        self.parts.worktrees().list(&self.main).unwrap()
    }

    fn threads(&self) -> Vec<Thread> {
        let profile = ProfileId::new("main");
        let listing = self.talks().threads(&self.workspace.id, &profile).unwrap();
        listing.items
    }

    fn place(&self, thread: &ThreadId) -> Place {
        let threads = self.threads();
        let thread = threads.iter().find(|it| it.id == *thread).unwrap();
        place(thread, &self.worktrees())
    }

    fn project(&self, name: &str) -> ProjectId {
        self.parts.projects().add(&self.main, name, "").unwrap().id
    }

    /// An older version has put the worktree in the project.
    fn put_in(&self, worktree: &Worktree, project: &ProjectId) {
        // What the thread of it says is read with the list.
        self.threads();
        let path = paths::Directory::database_path().unwrap();
        let row = [worktree.cwd.to_str().unwrap(), project.as_str()];
        let row = row.map(str::to_string);
        let sql = "UPDATE worktree SET project = ?2 WHERE cwd = ?1";
        let database = Database::open(&path).unwrap();
        let changed = database
            .write(move |it| Ok::<_, db::Error>(it.execute(sql, row)?))
            .unwrap();
        assert_eq!(changed, 1);
    }

    /// Makes a worktree and opens it.
    fn open_worktree(&self, branch: &str) -> (Workspace, Worktree) {
        let worktree = add(self.parts.worktrees(), &self.main, branch).unwrap();
        let workspaces = self.parts.workspaces();
        let open = workspaces.add_worktree(&worktree.cwd, &self.main);
        (open.unwrap(), worktree)
    }

    fn world(&self) -> project_rules::World<'_> {
        project_rules::World {
            talks: self.talks(),
            projects: self.parts.projects(),
            worktrees: self.parts.worktrees(),
            workspaces: self.parts.workspaces(),
            workspace: &self.workspace,
        }
    }

    fn loss(&self, worktree: &Worktree) -> Result<Loss, worktree::Error> {
        self.parts.worktrees().loss(&self.main, &worktree.id)
    }

    fn remove(
        &self,
        worktree: &Worktree,
        agreed: &Loss,
        with_branch: bool,
    ) -> Result<(), worktree::Error> {
        let worktrees = self.parts.worktrees();
        worktrees.remove(&self.main, &worktree.id, agreed, with_branch)
    }

    fn status(&self, thread: &ThreadId) -> ThreadStatus {
        self.talks().read(thread).unwrap().thread.status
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
    project_rules::projects_are_named_described_and_archived(test.world());
}

#[test]
fn a_worktree_has_threads_of_its_own_which_survive_it() {
    let world = World::new();
    let test = world.open();
    project_rules::a_worktree_has_threads_of_its_own_which_survive_it(test.world());
}

#[test]
fn a_new_thread_moves_only_inside_its_workspace() {
    let world = World::new();
    let test = world.open();
    let other = test.parts.workspaces().add(&world.root.join("other"));
    project_rules::a_new_thread_moves_only_inside_its_workspace(
        test.world(),
        &other.unwrap(),
    );
}

#[test]
fn a_worktree_is_where_the_user_wants_it_and_git_knows_it() {
    let world = World::new();
    let test = world.open();
    let usual = add(test.parts.worktrees(), &test.main, "feature/invoices").unwrap();
    let place = test.main.join(".claude/worktrees/feature-invoices");
    assert_eq!(usual.cwd, place);
    assert_eq!(usual.name, "feature/invoices");
    assert_eq!(fs::read_to_string(place.join("a.txt")).unwrap(), "a");
    // The main folder has no new files by it.
    assert_eq!(git(&test.main, &["status", "--porcelain"]), "");
    let listed = git(&test.main, &["worktree", "list"]);
    assert!(listed.contains(place.to_str().unwrap()), "{listed}");

    let new = |branch: &str, folder: &str| New {
        main: test.main.clone(),
        branch: branch.into(),
        from: Some(" main ".into()),
        folder: Some(folder.into()),
    };
    let beside = test.parts.worktrees().add(&new("beside", "../beside"));
    assert_eq!(beside.unwrap().cwd, world.root.join("beside"));
    // What git refuses leaves nothing behind, and its words are for the user.
    let taken = test.parts.worktrees().add(&new("another", "../beside"));
    let taken = taken.unwrap_err();
    assert!(taken.is_refusal());
    assert!(taken.to_string().contains("already exists"), "{taken}");
    assert_eq!(test.worktrees().len(), 2);
}

#[test]
fn a_worktree_of_a_terminal_comes_and_goes_by_itself() {
    let world = World::new();
    let theirs = world.root.join("theirs");
    let place = theirs.to_str().unwrap();
    let said = [Said::User("Fix it"), Said::Claude("Fixed")];
    world.stored.store(&theirs, &uuid(1), &said, Duration::ZERO);
    let (test, id) = (world.open(), ThreadId::new(uuid(1)));
    // The workspace is in sight, so it is watched.
    test.parts.worktrees().watch(Some(&test.main));
    assert_eq!(test.worktrees(), []);

    let mut changed = test.parts.worktrees().changed();
    let mut wait = || until(|| changed.try_recv().is_ok_and(|it| it == test.main));
    git(&test.main, &["worktree", "add", "-b", "theirs", place]);
    wait();
    let worktree = test.worktrees().remove(0);
    assert_eq!((&worktree.cwd, &worktree.project), (&theirs, &None));
    assert_eq!(test.place(&id), Place::Worktree(None, worktree.id.clone()));

    let project = test.project("Invoices");
    test.put_in(&worktree, &project);
    let inside = Place::Worktree(Some(project.clone()), worktree.id);
    assert_eq!(test.place(&id), inside);

    // Nobody has asked Aigent, and the thread stays with the project all the same.
    git(&test.main, &["worktree", "remove", place]);
    until(|| test.worktrees().is_empty());
    wait();
    assert_eq!(test.place(&id), Place::Project(project.clone()));

    // The user can say otherwise, and that holds after a restart.
    test.talks().move_to(&id, None).unwrap();
    assert_eq!(test.place(&id), Place::Workspace);
    drop(test);
    let test = world.open();
    assert_eq!(test.place(&id), Place::Workspace);
    test.talks().move_to(&id, Some(&project)).unwrap();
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
    let worktree = add(test.parts.worktrees(), &test.main, "invoices").unwrap();
    let clean = test.loss(&worktree).unwrap();
    let expected = Loss {
        branch: Some("invoices".into()),
        ..Loss::default()
    };
    assert_eq!(clean, expected);
    let new = worktree.cwd.join("new.txt");
    fs::write(&new, "new").unwrap();
    let remove = |agreed: &Loss| test.remove(&worktree, agreed, false);
    let refused = remove(&clean).unwrap_err();
    assert!(refused.is_refusal());
    assert_eq!(fs::read_to_string(&new).unwrap(), "new");
    assert_eq!(test.worktrees(), std::slice::from_ref(&worktree));

    let loss = test.loss(&worktree).unwrap();
    assert_eq!(loss.files[0].path, "new.txt");
    remove(&loss).unwrap();
    assert!(!worktree.cwd.exists());
    assert_eq!(test.worktrees(), []);
    let branches = git(&test.main, &["branch", "--list", "invoices"]);
    assert_eq!(branches.trim(), "invoices");
}

#[test]
fn a_worktree_that_is_a_repository_of_an_older_version_is_not_removed() {
    let world = World::new();
    let test = world.open();
    let worktree = add(test.parts.worktrees(), &test.main, "invoices").unwrap();
    test.parts.workspaces().add(&worktree.cwd).unwrap();
    let error = test.loss(&worktree).unwrap_err();
    assert!(error.is_refusal());
    let agreed = Loss {
        branch: Some("invoices".into()),
        ..Loss::default()
    };
    let removed = test.remove(&worktree, &agreed, true);
    assert!(removed.unwrap_err().is_refusal());
    assert!(worktree.cwd.join("a.txt").exists());
}

#[test]
fn claude_runs_in_the_worktree_and_ends_with_it() {
    let world = World::new();
    let test = world.open();
    let project = test.project("Invoices");
    let (open, worktree) = test.open_worktree("invoices");
    test.put_in(&worktree, &project);
    let main = ProfileId::new("main");
    let thread = test.talks().add(&open.id, &main, None).unwrap().id;
    test.talks().watch(Some(&thread));
    test.talks()
        .send(&thread, "write Working", SendMode::AfterTurn)
        .unwrap();
    until(|| test.status(&thread) == ThreadStatus::Working);
    let process = *world.claude.starts().last().unwrap();
    let folder = Environment::inherited()
        .command("lsof")
        .args(["-a", "-d", "cwd", "-Fn", "-p", &process.to_string()])
        .output()
        .unwrap();
    let folder = String::from_utf8(folder.stdout).unwrap();
    let cwd = worktree.cwd.to_str().unwrap();
    assert!(folder.contains(cwd), "{folder}");

    // One that must not go lets Claude work.
    let wrong = Loss::default();
    let refused = test.remove(&worktree, &wrong, false);
    assert!(refused.unwrap_err().is_refusal());
    assert_eq!(test.status(&thread), ThreadStatus::Working);

    let loss = test.loss(&worktree).unwrap();
    test.remove(&worktree, &loss, false).unwrap();
    assert_eq!(test.status(&thread), ThreadStatus::Idle);
    assert_eq!(test.place(&thread), Place::Project(project));
    until(|| {
        let asked = Environment::inherited()
            .command("kill")
            .args(["-0", &process.to_string()])
            .output();
        !asked.unwrap().status.success()
    });
    // There is nowhere to work any more.
    let error = test
        .talks()
        .send(&thread, "Go on", SendMode::AfterTurn)
        .unwrap_err();
    assert!(error.is_refusal());
}

#[test]
fn a_workspace_that_comes_back_has_its_projects() {
    let world = World::new();
    let test = world.open();
    let project = test.project("Invoices");
    let worktree = add(test.parts.worktrees(), &test.main, "invoices").unwrap();
    test.put_in(&worktree, &project);
    test.parts.workspaces().remove(&test.workspace.id).unwrap();
    let again = test.parts.workspaces().add(&test.main).unwrap();
    let projects = test.parts.projects().list(&again.cwd).unwrap();
    assert_eq!(
        (projects[0].id.clone(), projects.len()),
        (project.clone(), 1)
    );
    let worktrees = test.worktrees();
    assert_eq!(worktrees[0].project, Some(project));
}

#[test]
fn a_folder_without_git_has_projects_and_no_worktrees() {
    let world = World::new();
    let test = world.open();
    let plain = world.root.join("plain");
    fs::create_dir(&plain).unwrap();
    test.parts.workspaces().add(&plain).unwrap();
    test.parts.projects().add(&plain, "Notes", "").unwrap();
    assert_eq!(test.parts.worktrees().list(&plain).unwrap(), []);
    let error = add(test.parts.worktrees(), &plain, "notes").unwrap_err();
    assert!(error.is_refusal());
    assert!(
        error.to_string().contains("in no git repository"),
        "{error}"
    );
}

#[test]
fn a_folder_that_nobody_needs_is_left_after_a_while() {
    let world = World::new();
    let path = paths::Directory::database_path().unwrap();
    let idle = Duration::from_millis(200);
    let store = Database::open(&path).unwrap();
    let test = world.over(LocalParts::with_idle_folders(store, idle));
    let other = world.root.join("other");
    // Whether nothing runs for it before the call.
    let look = |cwd: &Path| {
        let is_new = !test.parts.folders().is_running(cwd);
        test.parts.folders().start(cwd).unwrap();
        is_new
    };
    test.parts.folders().show(std::slice::from_ref(&test.main));
    assert!(look(&test.main) && look(&other));
    thread::sleep(idle * 5);
    assert!(!look(&test.main), "the window works over it");
    assert!(look(&other), "it has ended and started again");

    // A document that is open there holds it no longer than the window does.
    let copies = LocalCopies::new(
        test.parts.folders().clone(),
        fs::Watches::new().unwrap(),
        buffer::OpenFiles::default(),
    );
    test.parts.folders().show(std::slice::from_ref(&other));
    let _document = copies.open(&other, "a.txt").unwrap();
    thread::sleep(idle * 5);
    assert!(!look(&other), "the window works over it");
    test.parts.folders().show(&[]);
    thread::sleep(idle * 5);
    assert!(look(&other), "it has ended under the open document");
}

#[test]
fn a_run_works_in_a_worktree_of_its_repository() {
    let world = World::new();
    let test = world.open();
    let parts = test.parts.with_workflows().unwrap();
    let engine = parts.workflows().unwrap();
    let owner = Owner {
        workspace: test.workspace.id.clone(),
        project: None,
    };
    let schemas = paths::Directory::schema_directory().unwrap();
    let schema =
        r#"{ "type": "object", "properties": { "title": { "type": "string" } } }"#;
    fs::write(schemas.join("page.json"), schema).unwrap();
    let definition = serde_json::json!({ "name": "Load", "steps": [{
        "id": "load", "brick": "fetch", "output": "page",
        "settings": { "url": "http://localhost:1/" }
    }] });
    let workflow = engine.save(&owner, None, &definition).unwrap();
    let create =
        |main: &Path, name: &str| parts.projects().add(main, name, "").unwrap().id;
    let own = create(&test.main, "Returns");
    let worktree = add(parts.worktrees(), &test.main, "returns").unwrap();
    let start = |project: &ProjectId, worktree: Option<&Worktree>| {
        engine.start(&NewRun {
            workflow: workflow.clone(),
            project: project.clone(),
            worktree: worktree.map(|it| it.id.clone()),
            input: None,
            max_cost_usd: 0.0,
        })
    };
    let refused =
        |result: Result<RunId, workflow::Error>| result.unwrap_err().to_string();

    let elsewhere = world.root.join("other");
    parts.workspaces().add(&elsewhere).unwrap();
    let foreign = create(&elsewhere, "Elsewhere");
    let theirs = add(parts.worktrees(), &elsewhere, "theirs").unwrap();
    let told = refused(start(&foreign, None));
    assert_eq!(told, "The project belongs to another workspace");
    let told = refused(start(&own, Some(&theirs)));
    assert!(told.contains("does not exist"), "{told}");
    let run = start(&own, Some(&worktree)).unwrap();
    assert_eq!(
        engine.run(&run).unwrap().worktree,
        Some(worktree.id.clone())
    );
    until(|| engine.run(&run).unwrap().state != State::Running);

    // The folder it would work in is that of the worktree.
    fs::remove_dir_all(&worktree.cwd).unwrap();
    let told = refused(start(&own, Some(&worktree)));
    assert!(told.contains(worktree.cwd.to_str().unwrap()), "{told}");
    parts.projects().set_archived(&own, true).unwrap();
    assert_eq!(refused(start(&own, None)), "The project is archived");
}

#[test]
fn what_nobody_has_asked_for_is_not_offered() {
    let folder = tempfile::tempdir().unwrap();
    let store = Database::open(&folder.path().join("aigent.db")).unwrap();
    let parts = LocalParts::new(store);
    assert!(parts.workflows().is_none());
    assert!(parts.conversations().is_none());
}
