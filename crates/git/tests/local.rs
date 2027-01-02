//! The repositories on the disk: what git says of them and what they say by themselves.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use buffer::OpenFiles;
use floem_rope::Rope;
use fs::Watches;
use git::support::{commit_all, repository};
use git::{ChangeKind, Changed, Error, LineChange, LocalRepositories, Repositories};
use process::Environment;

/// Far more than it takes on a busy computer.
const LIMIT: Duration = Duration::from_secs(20);

struct Test {
    folder: tempfile::TempDir,
    open_files: OpenFiles,
    git: LocalRepositories,
    changed: mpsc::Receiver<Changed>,
}

fn start() -> Test {
    start_with(Environment::inherited())
}

fn start_with(environment: Environment) -> Test {
    let folder = tempfile::tempdir().unwrap();
    let open_files = OpenFiles::default();
    let watches = Watches::new().unwrap();
    let git = LocalRepositories::new(watches, open_files.clone(), environment);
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
        open_files,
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

    /// Until nothing more is told: the system can tell late of how the folders were made.
    fn wait_for_rest(&self) {
        while self.changed.recv_timeout(Duration::from_secs(1)).is_ok() {}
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

#[test]
fn changes_on_the_disk_are_told_and_then_known() {
    let test = start();
    let cwd = test.folder("app", &["a.md", "b.md"]);
    commit_all(&init(&cwd));
    let status = test.git.status(&cwd).unwrap();
    assert_eq!(status.branch.as_deref(), Some("main"));
    assert_eq!(status.changes, []);
    let changed = Changed::Status(cwd.clone());
    fs::write(cwd.join("a.md"), "another").unwrap();
    test.wait_for(&changed);
    assert_eq!(
        test.changes(&cwd),
        [("a.md".to_string(), ChangeKind::Modified)]
    );
    // The text is another, and the list is the same.
    test.wait_for_rest();
    fs::write(cwd.join("a.md"), "and another").unwrap();
    let told = test.changed.recv_timeout(LIMIT).unwrap();
    assert_eq!(told, Changed::Patches(cwd));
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
    for (name, value) in [("user.name", "Me"), ("user.email", "me@example.invalid")]
    {
        config.set_str(name, value).unwrap();
    }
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
    commit_all(&init(&cwd));
    test.wait_for(&Changed::Status(cwd.clone()));
    let status = test.git.status(&cwd).unwrap();
    assert!(status.branch.is_some());
}

#[test]
fn a_folder_that_nobody_uses_is_not_looked_at_until_it_is_asked_for() {
    let test = start();
    let used = test.folder("used", &["a.md"]);
    let left = test.folder("left", &["a.md"]);
    let closed = test.folder("closed", &["a.md"]);
    let folders = [&used, &left, &closed];
    for cwd in folders {
        commit_all(&init(cwd));
        test.git.status(cwd).unwrap();
    }
    test.wait_for_rest();
    test.git.close(&closed);
    test.git.watch_only(std::slice::from_ref(&used));
    // The watch of the other one ends on another thread.
    thread::sleep(Duration::from_secs(1));
    for cwd in folders {
        fs::write(cwd.join("a.md"), "another").unwrap();
    }
    test.wait_for(&Changed::Patches(used.clone()));
    let mut told = Vec::new();
    while let Ok(event) = test.changed.recv_timeout(Duration::from_secs(1)) {
        told.push(event);
    }
    let of_used = [
        Changed::Status(used.clone()),
        Changed::Patches(used.clone()),
    ];
    assert!(told.iter().all(|it| of_used.contains(it)), "{told:?}");
    for cwd in folders {
        assert_eq!(test.changes(cwd).len(), 1, "{cwd:?}");
    }
}

#[test]
fn what_is_written_and_not_saved_is_compared() {
    let test = start();
    let cwd = test.folder("app", &["a.md"]);
    fs::create_dir(cwd.join("sub")).unwrap();
    fs::write(cwd.join("sub/b.md"), "sub/b.md").unwrap();
    commit_all(&init(&cwd));
    // The window works over a part of the repository, by a link.
    let link = test.folder.path().join("link");
    fs::symlink(&cwd, &link).unwrap();
    let sub = link.join("sub");
    for (opened, asked) in [
        (sub.join("b.md"), "b.md"),
        (sub.join("../a.md"), "../a.md"),
        (link.join("a.md"), "../a.md"),
    ] {
        let _open = test.open_files.open(&opened, Rope::from("written\n"));
        let patch = test.git.diff(&sub, Some(asked)).unwrap();
        assert!(patch.text.contains("+written"), "{asked}: {}", patch.text);
        assert_eq!(patch.files[0].path, asked);
        let changes = test.git.line_changes(&sub, &sub.join(asked)).unwrap();
        let change = LineChange {
            start: 0,
            count: 1,
            removed: 1,
        };
        assert_eq!(changes, Some(vec![change]), "{asked}");
    }
    let changes = test.git.line_changes(&sub, &sub.join("b.md")).unwrap();
    assert_eq!(changes, Some(vec![]), "it is as it was committed");
    let elsewhere = test.folder("elsewhere", &["a.md"]);
    let path = elsewhere.join("a.md");
    assert_eq!(test.git.line_changes(&elsewhere, &path).unwrap(), None);
}

#[test]
fn a_file_that_is_looked_at_is_heard_of_also_above_the_folder() {
    let (held, _repository) = repository(&["a.txt", "sub/a.txt"]);
    let test = start();
    let sub = held.path().join("sub");
    test.git.diff(&sub, Some("../a.txt")).unwrap();
    test.wait_for_rest();
    fs::write(held.path().join("a.txt"), "another").unwrap();
    test.wait_for(&Changed::Status(sub.clone()));
    let expected = [("../a.txt".to_string(), ChangeKind::Modified)];
    assert_eq!(test.changes(&sub), expected);
}

#[test]
fn a_folder_that_is_gone_and_a_commit_without_a_message_are_told() {
    let test = start();
    let gone = test.folder.path().join("gone");
    let error = test.git.status(&gone).unwrap_err();
    assert!(matches!(error, Error::NoFolder(cwd) if cwd == gone));
    let cwd = test.folder("app", &["a.md"]);
    let error = test.git.commit(&gone, "First").unwrap_err();
    assert!(matches!(error, Error::NoFolder(_)));
    let error = test.git.commit(&cwd, " \n").unwrap_err();
    assert_eq!(error.to_string(), "A commit needs a message");
}
