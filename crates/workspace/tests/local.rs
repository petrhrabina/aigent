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

    test.store.move_to(&added[2].id, 0).unwrap();
    assert!(told());
    test.store.rename(&added[0].id, "  Shop ").unwrap();
    assert!(told());
    assert_eq!(test.store.remove(&added[1].id).unwrap(), added[1]);
    assert!(told());
    assert!(!told());

    let next = open(test.folder.path());
    assert_eq!(names(&next), ["c", "Shop"]);
    assert_eq!(next.list().unwrap()[0], added[2]);
    assert!(added[1].cwd.join("a.md").is_file(), "the folder stays");
}

#[test]
fn they_keep_their_order() {
    let test = Test::new();
    let ids = ["a", "b", "c", "d"].map(|name| test.add(name).id);

    test.store.move_to(&ids[0], 2).unwrap();
    assert_eq!(test.names(), ["b", "c", "a", "d"]);
    test.store.move_to(&ids[3], 0).unwrap();
    assert_eq!(test.names(), ["d", "b", "c", "a"]);
    test.store.move_to(&ids[1], 1).unwrap();
    assert_eq!(test.names(), ["d", "b", "c", "a"]);

    test.store.remove(&ids[1]).unwrap();
    test.add("e");
    assert_eq!(test.names(), ["d", "c", "a", "e"]);
    // A name can be there twice, a folder not.
    test.store.rename(&ids[2], "a").unwrap();
    assert_eq!(test.names(), ["d", "a", "a", "e"]);

    let error = test.store.move_to(&ids[0], 4).unwrap_err();
    assert!(matches!(error, Error::Outside { to: 4, count: 4 }));
    assert_eq!(test.names(), ["d", "a", "a", "e"]);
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
        test.store.move_to(&nobody, 0).unwrap_err(),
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
