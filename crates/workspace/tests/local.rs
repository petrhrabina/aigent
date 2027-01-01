//! The list as the application uses it: over a database in a file and folders on the disk.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::path::{Path, PathBuf};

use db::Database;
use tempfile::TempDir;
use workspace::{Error, LocalStore, Store, Workspace, WorkspaceId};

struct Test {
    folder: TempDir,
    store: LocalStore,
}

impl Test {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let store = open(folder.path());
        Self { folder, store }
    }

    /// A new folder with a file.
    fn folder(&self, name: &str) -> PathBuf {
        let cwd = fs::canonicalize(self.folder.path()).unwrap().join(name);
        fs::create_dir(&cwd).unwrap();
        fs::write(cwd.join("a.md"), "").unwrap();
        cwd
    }

    fn add(&self, name: &str) -> Workspace {
        self.store.add(&self.folder(name)).unwrap()
    }

    fn names(&self) -> Vec<String> {
        names(&self.store)
    }
}

fn open(folder: &Path) -> LocalStore {
    LocalStore::new(Database::open(&folder.join("aigent.db")).unwrap())
}

fn names(store: &LocalStore) -> Vec<String> {
    let list = store.list().unwrap();
    list.into_iter().map(|it| it.name).collect()
}

#[test]
fn a_change_is_told_and_is_there_after_the_next_start() {
    let test = Test::new();
    let mut changed = test.store.changed();
    let mut told = || changed.try_recv().is_ok();
    let added = ["a", "b", "c"].map(|name| {
        let added = test.add(name);
        assert!(told());
        added
    });
    assert_eq!(test.names(), ["a", "b", "c"]);

    test.store.shift(&added[2].id, true).unwrap();
    assert!(told());
    test.store.rename(&added[0].id, "  Shop ").unwrap();
    assert!(told());
    assert_eq!(test.store.remove(&added[1].id).unwrap(), [added[1].clone()]);
    assert!(told());
    assert!(!told());

    let next = open(test.folder.path());
    assert_eq!(names(&next), ["Shop", "c"]);
    assert_eq!(next.list().unwrap()[1], added[2]);
    assert!(added[1].cwd.join("a.md").is_file(), "the folder stays");
}

#[test]
fn they_keep_their_order() {
    let test = Test::new();
    let ids = ["a", "b", "c", "d"].map(|name| test.add(name).id);

    test.store.shift(&ids[0], false).unwrap();
    assert_eq!(test.names(), ["b", "a", "c", "d"]);
    test.store.shift(&ids[3], true).unwrap();
    assert_eq!(test.names(), ["b", "a", "d", "c"]);
    // At the end it stays.
    test.store.shift(&ids[1], true).unwrap();
    test.store.shift(&ids[2], false).unwrap();
    assert_eq!(test.names(), ["b", "a", "d", "c"]);

    test.store.remove(&ids[1]).unwrap();
    test.add("e");
    assert_eq!(test.names(), ["a", "d", "c", "e"]);
    // A name can be there twice, a folder not.
    test.store.rename(&ids[2], "a").unwrap();
    assert_eq!(test.names(), ["a", "d", "a", "e"]);
}

#[test]
fn a_worktree_is_of_its_repository_and_goes_with_it() {
    let test = Test::new();
    let [app, other] = ["app", "other"].map(|name| test.add(name));
    let [first, second, lone] =
        ["first", "second", "lone"].map(|name| test.folder(name));
    let first = test.store.add_worktree(&first, &app.cwd).unwrap();
    let second = test.store.add_worktree(&second, &app.cwd).unwrap();
    assert_eq!(test.names(), ["app", "first", "second", "other"]);
    for worktree in [&first, &second] {
        assert!(worktree.is_worktree());
        assert_eq!((worktree.owner(), &worktree.main), (&app.id, &app.cwd));
    }
    assert_eq!((app.owner(), &app.main), (&app.id, &app.cwd));
    let twice = test.store.add_worktree(&first.cwd, &app.cwd).unwrap_err();
    assert!(matches!(twice, Error::Known(_)), "{twice}");

    // The main folder comes along with the first of its worktrees.
    let main = test.folder("main");
    let lone = test.store.add_worktree(&lone, &main).unwrap();
    let all = ["app", "first", "second", "other", "main", "lone"];
    assert_eq!(test.names(), all);
    assert_eq!(test.store.find(lone.owner()).unwrap().cwd, main);

    test.store.remove(&first.id).unwrap();
    assert_eq!(test.names(), ["app", "second", "other", "main", "lone"]);
    let removed = test.store.remove(&app.id).unwrap();
    assert_eq!(removed, [app, second]);
    assert_eq!(test.names(), ["other", "main", "lone"]);
    assert_eq!(test.store.list().unwrap()[0], other);
}

#[test]
fn a_folder_is_a_workspace_only_once() {
    let test = Test::new();
    let cwd = test.folder("app");
    let added = test.store.add(&cwd).unwrap();
    assert_eq!((added.name.as_str(), &added.cwd), ("app", &cwd));
    let link = test.folder.path().join("link");
    fs::symlink(&cwd, &link).unwrap();
    // The disk of a Mac does not tell letters by their case, that of the tests on GitHub does.
    let other_case = cwd.with_file_name("APP");
    let other_case = if other_case.exists() {
        other_case
    } else {
        cwd.clone()
    };
    for (folder, message) in [
        (cwd.clone(), "is a workspace already"),
        (link, "is a workspace already"),
        (other_case, "is a workspace already"),
        (cwd.join("."), "is a workspace already"),
        (cwd.join("a.md"), "is not a folder"),
        (cwd.join("none"), "does not exist"),
    ] {
        let error = test.store.add(&folder).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
    assert_eq!(test.names(), ["app"]);

    test.store.remove(&added.id).unwrap();
    assert_ne!(test.store.add(&cwd).unwrap().id, added.id);
}

#[test]
fn a_folder_without_a_full_path_is_refused() {
    let test = Test::new();
    let error = test.store.add_as("a", Path::new("code/a")).unwrap_err();
    assert!(matches!(error, Error::Path(_)), "{error}");
    assert_eq!(test.names(), [""; 0]);
}

#[test]
fn a_name_is_not_empty() {
    let test = Test::new();
    let added = test.add("app");
    let error = test.store.rename(&added.id, " ").unwrap_err();
    assert_eq!(error.to_string(), "A workspace needs a name");
    assert_eq!(test.names(), ["app"]);
}

#[test]
fn an_unknown_one_is_told() {
    let test = Test::new();
    test.add("a");
    let nobody = WorkspaceId::new("nobody");
    for error in [
        test.store.rename(&nobody, "b").unwrap_err(),
        test.store.shift(&nobody, true).unwrap_err(),
        test.store.remove(&nobody).unwrap_err(),
        test.store.find(&nobody).unwrap_err(),
    ] {
        assert!(matches!(error, Error::Unknown(_)), "{error}");
        assert!(error.to_string().contains("nobody"), "{error}");
    }
    assert_eq!(test.names(), ["a"]);
}

#[test]
fn one_whose_folder_is_gone_stays_and_says_so() {
    let test = Test::new();
    let added = test.add("app");
    let is_missing = || test.store.find(&added.id).unwrap().missing;
    assert!(!is_missing());
    fs::remove_dir_all(&added.cwd).unwrap();
    assert!(is_missing());
    assert_eq!(test.names(), ["app"]);
}
