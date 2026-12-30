//! The repositories on the disk: what git says of them and what they say by themselves.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use git::{ChangeKind, Changed, Error, LocalRepositories, Repositories};
use process::Environment;
use root::Roots;
use rpc::proxy::ProxyRequest;

/// Far more than it takes on a busy computer.
const LIMIT: Duration = Duration::from_secs(20);

struct Test {
    folder: tempfile::TempDir,
    roots: Roots,
    git: LocalRepositories,
    changed: mpsc::Receiver<Changed>,
}

fn start() -> Test {
    start_with(Environment::inherited())
}

/// With a home folder of its own, which there can be once in a process: nextest gives each test one.
fn start_with(environment: Environment) -> Test {
    let folder = tempfile::tempdir().unwrap();
    paths::Directory::set_home(&folder.path().join("home")).unwrap();
    let roots = Roots::new(root::IDLE, environment);
    let git = LocalRepositories::new(roots.clone());
    let (sender, changed) = mpsc::channel();
    let heard = git.changed();
    // The stream has no wait with a limit, the channel has.
    thread::spawn(move || {
        for event in futures::executor::block_on_stream(heard) {
            if sender.send(event).is_err() {
                return;
            }
        }
    });
    Test {
        folder,
        roots,
        git,
        changed,
    }
}

impl Test {
    /// Makes a folder with these files, whose text is their path.
    fn folder(&self, name: &str, files: &[&str]) -> PathBuf {
        let cwd = self.folder.path().join(name);
        fs::create_dir(&cwd).unwrap();
        for file in files {
            fs::write(cwd.join(file), file).unwrap();
        }
        cwd
    }

    fn wait_for(&self, event: &Changed) {
        while self
            .changed
            .recv_timeout(LIMIT)
            .unwrap_or_else(|_| panic!("{event:?} did not come"))
            != *event
        {}
    }

    /// The proxy watches the files once it has answered.
    fn watch(&self, cwd: &Path) {
        let request = ProxyRequest::GetOpenFilesContent {};
        self.roots.ask(cwd, |root| root.request(request)).unwrap();
    }

    fn changes(&self, cwd: &Path) -> Vec<(String, ChangeKind)> {
        let changes = self.git.status(cwd).unwrap().changes.into_iter();
        changes.map(|it| (it.path, it.kind)).collect()
    }
}

fn init(cwd: &Path) -> git2::Repository {
    let mut options = git2::RepositoryInitOptions::new();
    options.initial_head("main");
    git2::Repository::init_opts(cwd, &options).unwrap()
}

/// Commits the files that are in the folder.
fn commit_all(repository: &git2::Repository) {
    let mut index = repository.index().unwrap();
    let all = git2::IndexAddOption::DEFAULT;
    index.add_all(["*"], all, None).unwrap();
    index.write().unwrap();
    let tree = repository.find_tree(index.write_tree().unwrap()).unwrap();
    let who = git2::Signature::now("Test", "test@example.invalid").unwrap();
    repository
        .commit(Some("HEAD"), &who, &who, "first", &tree, &[])
        .unwrap();
}

#[test]
fn changes_on_the_disk_are_told_and_then_known() {
    let test = start();
    let cwd = test.folder("app", &["a.md", "b.md"]);
    commit_all(&init(&cwd));
    let status = test.git.status(&cwd).unwrap();
    assert_eq!(status.branch.as_deref(), Some("main"));
    assert_eq!(status.changes, []);
    let changed = Changed::Status(cwd.clone());
    // The first state is told too.
    test.wait_for(&changed);
    // The proxy watches the files once it has answered.
    test.watch(&cwd);

    fs::write(cwd.join("a.md"), "another").unwrap();
    test.wait_for(&changed);
    assert_eq!(
        test.changes(&cwd),
        [("a.md".to_string(), ChangeKind::Modified)]
    );
}

#[test]
fn a_commit_waits_for_the_environment_and_nothing_waits_for_its_hook() {
    for name in ["GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM"] {
        #[expect(
            unsafe_code,
            clippy::disallowed_methods,
            reason = "std has no safe way to change the environment of its process, which the code under test reads. nextest gives each test a process of its own"
        )]
        // SAFETY: nextest gives each test a process of its own, and nothing else runs in it yet.
        unsafe {
            std::env::set_var(name, "/dev/null");
        };
    }
    let environment = Environment::unknown();
    let test = start_with(environment.clone());
    let cwd = test.folder("app", &["a.md"]);
    let repository = init(&cwd);
    commit_all(&repository);
    let mut config = repository.config().unwrap();
    config.set_str("user.name", "Test").unwrap();
    config
        .set_str("user.email", "test@example.invalid")
        .unwrap();
    // The hook says that it runs and ends when it is let go.
    let hook = cwd.join(".git/hooks/pre-commit");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    let script = "#!/bin/sh\ntouch .git/runs\n\
                  while [ ! -e .git/go ]; do sleep 0.02; done\n";
    fs::write(&hook, script).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(cwd.join("a.md"), "another").unwrap();
    let index = || {
        repository
            .statuses(None)
            .unwrap()
            .iter()
            .next()
            .unwrap()
            .status()
    };

    let git = &test.git;
    thread::scope(|scope| {
        let committing = scope.spawn(|| {
            git.set_staged(&cwd, &["a.md".to_string()], true)?;
            git.commit(&cwd, "Second")
        });
        thread::sleep(Duration::from_millis(200));
        assert!(!index().is_index_modified(), "it did not wait");
        environment.tell();
        let started = std::time::Instant::now();
        while !cwd.join(".git/runs").exists() {
            assert!(started.elapsed() < LIMIT, "the hook does not run");
            thread::sleep(Duration::from_millis(10));
        }
        // It can be read and compared meanwhile.
        assert_eq!(git.status(&cwd).unwrap().changes.len(), 1);
        let patch = git.diff(&cwd, Some("a.md")).unwrap();
        assert!(patch.text.contains("+another"));
        assert!(!committing.is_finished());
        fs::write(cwd.join(".git/go"), "").unwrap();
        committing.join().unwrap().unwrap();
    });
    assert_eq!(test.changes(&cwd), []);
}

#[test]
fn a_folder_without_a_repository_has_no_branch_until_one_is_made() {
    let test = start();
    let cwd = test.folder("app", &["a.md"]);
    let status = test.git.status(&cwd).unwrap();
    assert_eq!((status.branch, status.changes.len()), (None, 0));
    test.watch(&cwd);

    commit_all(&init(&cwd));
    test.wait_for(&Changed::Status(cwd.clone()));
    let status = test.git.status(&cwd).unwrap();
    assert!(status.branch.is_some());
}

#[test]
fn a_closed_folder_starts_anew_with_its_next_use() {
    let test = start();
    let cwd = test.folder("app", &["a.md"]);
    commit_all(&init(&cwd));
    // Each proxy tells the first state of git it finds.
    for _ in 0..2 {
        test.git.status(&cwd).unwrap();
        test.wait_for(&Changed::Status(cwd.clone()));
        test.roots.close(&cwd);
    }
}

#[test]
fn a_folder_that_is_gone_and_a_commit_without_a_message_are_told() {
    let test = start();
    let gone = test.folder.path().join("gone");
    let error = test.git.status(&gone).unwrap_err();
    assert!(matches!(error, Error::NoFolder(cwd) if cwd == gone));
    let cwd = test.folder("app", &["a.md"]);
    let error = test.git.commit(&cwd, " \n").unwrap_err();
    assert_eq!(error.to_string(), "A commit needs a message");
}
