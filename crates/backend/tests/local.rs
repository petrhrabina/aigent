//! The backend over real folders: what it answers and what it says by itself.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread;
use std::time::Duration;

use backend::LocalBackend;
use domain::{Backend, BackendEvent, ChangeKind, ErrorKind, Feature};
use store::Store;

/// Far more than it takes on a busy computer.
const LIMIT: Duration = Duration::from_secs(20);

struct Test {
    folder: tempfile::TempDir,
    backend: LocalBackend,
    events: mpsc::Receiver<BackendEvent>,
}

/// A backend with a home folder of its own, which it can have once in a process: nextest gives each
/// test one.
fn start() -> Test {
    let folder = tempfile::tempdir().unwrap();
    paths::Directory::set_home(&folder.path().join("home")).unwrap();
    let backend = LocalBackend::new(open_store());
    let (sender, events) = mpsc::channel();
    let heard = backend.events();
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
        backend,
        events,
    }
}

fn open_store() -> Store {
    Store::open(&paths::Directory::database_path().unwrap()).unwrap()
}

impl Test {
    /// Makes a folder with these files, whose text is their path.
    fn folder(&self, name: &str, files: &[&str]) -> PathBuf {
        let cwd = self.folder.path().join(name);
        fs::create_dir(&cwd).unwrap();
        for file in files {
            let path = cwd.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, file).unwrap();
        }
        cwd
    }

    fn wait_for(&self, event: &BackendEvent) {
        while self
            .events
            .recv_timeout(LIMIT)
            .unwrap_or_else(|_| panic!("{event:?} did not come"))
            != *event
        {}
    }

    /// The paths in a folder, those of folders end with a slash.
    fn files(&self, cwd: &Path, folder: &str) -> Vec<String> {
        let listing = self.backend.files(cwd, folder).unwrap();
        assert_eq!(listing.problems, []);
        let entries = listing.items.into_iter();
        entries
            .map(|it| it.path + if it.is_folder { "/" } else { "" })
            .collect()
    }

    fn changes(&self, cwd: &Path) -> Vec<(String, ChangeKind)> {
        let changes = self.backend.git_status(cwd).unwrap().changes.into_iter();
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
fn a_folder_is_listed_one_level_at_a_time() {
    let test = start();
    let cwd = test.folder("app", &["src/bin/a.rs", "src/b.rs", "B.md", "a.md"]);
    init(&cwd);
    fs::write(cwd.join(".DS_Store"), "").unwrap();
    assert_eq!(test.files(&cwd, ""), ["src/", "a.md", "B.md"]);
    assert_eq!(test.files(&cwd, "src"), ["src/bin/", "src/b.rs"]);
    assert_eq!(test.files(&cwd, "src/bin"), ["src/bin/a.rs"]);

    let gone = test.backend.files(&cwd, "lib").unwrap_err();
    assert_eq!(gone.kind, ErrorKind::NotFound);
    let file = test.backend.files(&cwd, "a.md").unwrap_err();
    // The reason of the system is kept.
    assert_eq!((file.kind, file.causes().len()), (ErrorKind::Failed, 1));
    let gone = test.backend.files(&cwd.join("gone"), "").unwrap_err();
    assert_eq!(gone.kind, ErrorKind::NotFound);
}

#[test]
fn a_file_that_cannot_be_shown_says_why() {
    let test = start();
    let cwd = test.folder("app", &["src/a.rs"]);
    fs::write(cwd.join("a.bin"), [0xff, 0x00]).unwrap();
    // It takes no room on the disk.
    let big = fs::File::create(cwd.join("big.txt")).unwrap();
    big.set_len(100 * 1024 * 1024 + 1).unwrap();

    let content = |path: &str| {
        let opened = test.backend.open_document(&cwd, path);
        opened.map(|opened| opened.text)
    };
    assert_eq!(content("src/a.rs").unwrap(), "src/a.rs");
    for (path, kind, message) in [
        ("a.bin", ErrorKind::Refused, "a.bin is not a text file"),
        (
            "big.txt",
            ErrorKind::Refused,
            "big.txt is too big to open, it has 101 MB and the limit is 100 MB",
        ),
        ("src", ErrorKind::Refused, "src is not a file"),
        ("b.rs", ErrorKind::NotFound, "The file b.rs does not exist"),
    ] {
        let error = content(path).unwrap_err();
        assert_eq!((error.kind, error.message.as_str()), (kind, message));
    }
}

#[test]
fn changes_on_the_disk_are_told_and_then_known() {
    let test = start();
    let cwd = test.folder("app", &["a.md", "b.md"]);
    commit_all(&init(&cwd));
    let status = test.backend.git_status(&cwd).unwrap();
    assert_eq!(status.branch.as_deref(), Some("main"));
    assert_eq!(status.changes, []);
    let changed = BackendEvent::GitChanged { cwd: cwd.clone() };
    // The first state is told too.
    test.wait_for(&changed);
    // The proxy watches the files once it has answered.
    test.files(&cwd, "");

    fs::write(cwd.join("a.md"), "another").unwrap();
    test.wait_for(&changed);
    assert_eq!(
        test.changes(&cwd),
        [("a.md".to_string(), ChangeKind::Modified)]
    );
    fs::remove_file(cwd.join("b.md")).unwrap();
    test.wait_for(&BackendEvent::FilesChanged { cwd: cwd.clone() });
    assert_eq!(test.files(&cwd, ""), ["a.md"]);
}

#[test]
fn a_commit_waits_for_the_environment_and_nothing_waits_for_its_hook() {
    for name in ["GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM"] {
        #[expect(
            unsafe_code,
            reason = "std has no safe way to change the environment of its process, which the code under test reads. nextest gives each test a process of its own"
        )]
        // SAFETY: nextest gives each test a process of its own, and nothing else runs in it yet.
        unsafe {
            std::env::set_var(name, "/dev/null");
        };
    }
    let mut test = start();
    let environment = Arc::new(OnceLock::new());
    test.backend = test.backend.with_environment(environment.clone());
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

    let backend = &test.backend;
    thread::scope(|scope| {
        let committing = scope.spawn(|| {
            backend.set_staged(&cwd, &["a.md".to_string()], true)?;
            backend.commit(&cwd, "Second")
        });
        thread::sleep(Duration::from_millis(200));
        assert!(!index().is_index_modified(), "it did not wait");
        environment.get_or_init(|| ());
        let started = std::time::Instant::now();
        while !cwd.join(".git/runs").exists() {
            assert!(started.elapsed() < LIMIT, "the hook does not run");
            thread::sleep(Duration::from_millis(10));
        }
        // It can be read and compared meanwhile.
        assert_eq!(backend.git_status(&cwd).unwrap().changes.len(), 1);
        let patch = backend.diff(&cwd, Some("a.md")).unwrap();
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
    let status = test.backend.git_status(&cwd).unwrap();
    assert_eq!((status.branch, status.changes.len()), (None, 0));
    test.files(&cwd, "");

    commit_all(&init(&cwd));
    test.wait_for(&BackendEvent::GitChanged { cwd: cwd.clone() });
    let status = test.backend.git_status(&cwd).unwrap();
    assert!(status.branch.is_some());
}

#[test]
fn a_closed_folder_starts_anew_with_its_next_use() {
    let test = start();
    let cwd = test.folder("app", &["a.md"]);
    commit_all(&init(&cwd));
    // Each proxy tells the first state of git it finds.
    for _ in 0..2 {
        test.backend.git_status(&cwd).unwrap();
        test.wait_for(&BackendEvent::GitChanged { cwd: cwd.clone() });
        test.backend.close_root(&cwd);
    }
}

#[test]
fn what_is_not_offered_is_an_error_of_its_own() {
    let test = start();
    let cwd = test.folder("app", &["a.md"]);
    assert!(test.backend.offers(Feature::Files));
    assert!(!test.backend.offers(Feature::Tasks));
    let error = test.backend.tasks(&cwd).unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotOffered);
    assert_eq!(error.message, "Not available yet: tasks");
}

/// What the list says, by names.
fn names(backend: &LocalBackend) -> Vec<String> {
    let workspaces = backend.workspaces().unwrap().items.into_iter();
    workspaces.map(|it| it.name).collect()
}

#[test]
fn workspaces_are_kept_and_each_change_of_them_is_told() {
    let test = start();
    let folders = ["a", "b", "c"].map(|name| test.folder(name, &["file"]));
    let added = folders.map(|cwd| test.backend.add_workspace(&cwd).unwrap());
    let told = || test.wait_for(&BackendEvent::WorkspacesChanged);
    for _ in &added {
        told();
    }
    assert_eq!(names(&test.backend), ["a", "b", "c"]);

    test.backend.move_workspace(&added[2].id, 0).unwrap();
    told();
    test.backend
        .rename_workspace(&added[0].id, "  Shop ")
        .unwrap();
    told();
    test.backend.remove_workspace(&added[1].id).unwrap();
    told();
    // Another start over the same home folder has the same list.
    let next = LocalBackend::new(open_store());
    assert_eq!(names(&next), ["c", "Shop"]);
    assert!(added[1].cwd.join("file").is_file(), "the folder stays");
}

#[test]
fn a_folder_is_a_workspace_only_once_and_a_name_is_not_empty() {
    let test = start();
    let cwd = test.folder("app", &["a.md"]);
    let added = test.backend.add_workspace(&cwd).unwrap();
    let link = test.folder.path().join("link");
    std::os::unix::fs::symlink(&cwd, &link).unwrap();
    for (folder, kind, message) in [
        (cwd.clone(), ErrorKind::Refused, "is a workspace already"),
        (link, ErrorKind::Refused, "is a workspace already"),
        // The disk of a Mac does not tell letters by their case.
        (
            cwd.with_file_name("APP"),
            ErrorKind::Refused,
            "is a workspace already",
        ),
        (cwd.join("a.md"), ErrorKind::Refused, "is not a folder"),
        (cwd.join("none"), ErrorKind::NotFound, "does not exist"),
    ] {
        let error = test.backend.add_workspace(&folder).unwrap_err();
        assert!(error.message.contains(message), "{error}");
        assert_eq!(error.kind, kind);
    }
    let error = test.backend.rename_workspace(&added.id, " ").unwrap_err();
    assert_eq!(error.message, "A workspace needs a name");
    assert_eq!(names(&test.backend), ["app"]);
}

#[test]
fn a_workspace_whose_folder_is_gone_stays_and_says_so() {
    let test = start();
    let cwd = test.folder("app", &["a.md"]);
    test.backend.add_workspace(&cwd).unwrap();
    let is_missing = || test.backend.workspaces().unwrap().items[0].missing;
    assert!(!is_missing());
    fs::remove_dir_all(&cwd).unwrap();
    assert!(is_missing());
}
