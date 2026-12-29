//! The store as the application uses it: over a file, by its public functions.

use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
    process::{self, Command},
    thread,
    time::{Duration, SystemTime},
};

use domain::{ErrorKind, ThreadId, WorkspaceId};
use paths::Directory;
use rusqlite::Connection;
use serde_json::{Value, json};
use store::{Store, ThreadMeta, WorkspaceRow};
use tempfile::TempDir;

/// A folder of the test and the path of its database.
fn place() -> (TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("aigent.db");
    (folder, path)
}

fn names(store: &Store) -> Vec<String> {
    let rows = store.workspaces().unwrap();
    rows.into_iter().map(|row| row.name).collect()
}

/// Workspaces of these names, each in the folder `/code/<name>`.
fn add(store: &Store, names: &[&str]) -> Vec<WorkspaceId> {
    let add = |name: &&str| {
        let cwd = Path::new("/code").join(name);
        store.add_workspace(name, &cwd).unwrap().id
    };
    names.iter().map(add).collect()
}

#[test]
fn a_fresh_database_is_empty() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.workspaces().unwrap(), []);
    assert_eq!(store.ui_state("window").unwrap(), None);
}

#[test]
fn the_database_of_the_application_opens_in_its_home_folder() {
    let (folder, _path) = place();
    let home = folder.path().join("home");
    Directory::set_home(home.clone()).unwrap();
    Store::open(&Directory::database_path().unwrap()).unwrap();
    assert!(home.join("aigent.db").is_file());
}

#[test]
fn everything_is_there_after_reopening() {
    let (_folder, path) = place();
    let window = json!({ "width": 1280, "tabs": ["ceník.md", null] });
    let store = Store::open(&path).unwrap();
    let row = store
        .add_workspace("Aigent", Path::new("/code/aigent"))
        .unwrap();
    store.set_ui_state("window", &window).unwrap();
    drop(store);

    let store = Store::open(&path).unwrap();
    let expected = WorkspaceRow {
        id: row.id,
        name: "Aigent".into(),
        cwd: "/code/aigent".into(),
    };
    assert_eq!(store.workspaces().unwrap(), [expected]);
    assert_eq!(store.ui_state("window").unwrap(), Some(window));
}

#[test]
fn workspaces_keep_their_order() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    let ids = add(&store, &["a", "b", "c", "d"]);

    store.move_workspace(&ids[0], 2).unwrap();
    assert_eq!(names(&store), ["b", "c", "a", "d"]);
    store.move_workspace(&ids[3], 0).unwrap();
    assert_eq!(names(&store), ["d", "b", "c", "a"]);
    store.move_workspace(&ids[1], 1).unwrap();
    assert_eq!(names(&store), ["d", "b", "c", "a"]);

    store.remove_workspace(&ids[1]).unwrap();
    add(&store, &["e"]);
    assert_eq!(names(&store), ["d", "c", "a", "e"]);
}

#[test]
fn a_renamed_workspace_stays_in_its_place() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    let ids = add(&store, &["a", "b"]);
    store.rename_workspace(&ids[0], "b").unwrap();
    assert_eq!(names(&store), ["b", "b"]);
    assert_eq!(store.workspaces().unwrap()[0].cwd, Path::new("/code/a"));
}

#[test]
fn one_folder_is_one_workspace() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    let ids = add(&store, &["a"]);
    for same in ["/code/a", "/code/a/", "/code/./a"] {
        let error = store.add_workspace("again", Path::new(same)).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Refused);
        assert!(error.message.contains(same), "{error}");
    }
    assert_eq!(names(&store), ["a"]);

    store.remove_workspace(&ids[0]).unwrap();
    assert_ne!(add(&store, &["a"]), ids);
}

#[test]
fn a_folder_without_a_full_path_is_refused() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    let error = store.add_workspace("a", Path::new("code/a")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Refused);
    assert_eq!(names(&store), [""; 0]);
}

#[test]
fn an_unknown_workspace_is_told() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    add(&store, &["a"]);
    let nobody = WorkspaceId::new("nobody");
    for result in [
        store.rename_workspace(&nobody, "b"),
        store.move_workspace(&nobody, 0),
        store.remove_workspace(&nobody),
    ] {
        let error = result.unwrap_err();
        assert_eq!(error.kind, ErrorKind::NotFound);
        assert!(error.message.contains("nobody"), "{error}");
    }
    assert_eq!(names(&store), ["a"]);
}

#[test]
fn a_move_behind_the_end_is_refused() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    let ids = add(&store, &["a", "b"]);
    let error = store.move_workspace(&ids[0], 2).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Refused);
    assert_eq!(names(&store), ["a", "b"]);
}

#[test]
fn a_value_of_the_state_is_replaced_and_removed() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    for value in [json!({ "a": [1.5, true] }), json!("text"), Value::Null] {
        store.set_ui_state("key", &value).unwrap();
        assert_eq!(store.ui_state("key").unwrap(), Some(value));
    }
    store.remove_ui_state("key").unwrap();
    assert_eq!(store.ui_state("key").unwrap(), None);
    store.remove_ui_state("key").unwrap();
}

/// The store writes only JSON, but the file can be changed by another program.
#[test]
fn what_is_not_json_is_refused_and_told() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    let other = Connection::open(&path).unwrap();
    let broken = "INSERT INTO ui_state VALUES ('key', '{ width')";
    other.execute(broken, []).unwrap_err();

    other
        .pragma_update(None, "ignore_check_constraints", true)
        .unwrap();
    other.execute(broken, []).unwrap();
    let error = store.ui_state("key").unwrap_err();
    assert_eq!(error.kind, ErrorKind::Failed);
    assert!(error.message.contains("key"), "{error}");
    assert_eq!(error.causes().len(), 1);
}

#[test]
fn writes_from_several_threads_all_arrive() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    thread::scope(|scope| {
        for thread in 0..8 {
            let store = store.clone();
            scope.spawn(move || {
                for number in 0..10 {
                    let name = format!("{thread}-{number}");
                    add(&store, &[&name]);
                    assert!(names(&store).contains(&name));
                }
            });
        }
    });
    let names = names(&store);
    assert_eq!(names.len(), 80);
    assert_eq!(names.iter().collect::<HashSet<_>>().len(), 80);
}

#[test]
fn a_file_that_is_no_database_is_told_and_stays() {
    let (_folder, path) = place();
    let content = "not a database ".repeat(1000);
    fs::write(&path, &content).unwrap();
    let error = Store::open(&path).err().unwrap();
    assert_eq!(error.kind, ErrorKind::Failed);
    assert!(error.message.contains(&path.display().to_string()));
    assert!(error.causes()[0].contains("not a database"), "{error:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), content);
}

#[test]
fn a_folder_that_is_not_there_is_told() {
    let (folder, _path) = place();
    let path = folder.path().join("nowhere/aigent.db");
    let error = Store::open(&path).err().unwrap();
    assert_eq!(error.kind, ErrorKind::Failed);
    assert!(!error.causes().is_empty());
}

/// The variable with the path of the database for [`child_that_ends_at_once`].
const CHILD: &str = "AIGENT_TEST_STORE_CHILD";

#[test]
#[ignore = "run in a child process"]
fn child_that_ends_at_once() {
    let Some(path) = env::var_os(CHILD) else {
        return;
    };
    let store = Store::open(Path::new(&path)).unwrap();
    add(&store, &["a"]);
    // Nothing is dropped, the thread that writes is still there.
    process::exit(7);
}

#[test]
fn a_confirmed_write_survives_the_end_of_the_process() {
    let (_folder, path) = place();
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", "child_that_ends_at_once", "--ignored"])
        .env(CHILD, &path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(7), "{output:?}");
    assert_eq!(names(&Store::open(&path).unwrap()), ["a"]);
}

fn meta(thread: &str, workspace: &WorkspaceId, cwd: &str) -> ThreadMeta {
    ThreadMeta {
        thread: ThreadId::new(thread),
        workspace: Some(workspace.clone()),
        cwd: cwd.into(),
        unread: true,
        draft: "Fix the …\nžluťoučký 🦭".into(),
        created: Some(
            SystemTime::UNIX_EPOCH + Duration::from_millis(1_700_000_000_123),
        ),
        options: Some(json!({ "model": "opus" })),
        queue: vec!["And \"then\"".into(), "🦭".into()],
    }
}

#[test]
fn what_is_known_of_a_thread_outlives_a_restart_and_its_workspace() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    let ids = add(&store, &["app", "other"]);
    let mut first = meta("a", &ids[0], "/code/app");
    let second = meta("b", &ids[1], "/code/other");
    store.set_thread_meta(&first).unwrap();
    store.set_thread_meta(&second).unwrap();
    first.unread = false;
    first.created = None;
    store.set_thread_meta(&first).unwrap();
    drop(store);

    let store = Store::open(&path).unwrap();
    let known = || store.thread_metas().unwrap();
    assert_eq!(known(), [first.clone(), second.clone()]);

    // Nothing that was written is lost with the workspace.
    store.remove_workspace(&ids[0]).unwrap();
    first.workspace = None;
    assert_eq!(known(), [first.clone(), second.clone()]);
    // A workspace that went away meanwhile is no error.
    first.workspace = Some(ids[0].clone());
    store.set_thread_meta(&first).unwrap();
    assert_eq!(known()[0].workspace, None);
    first.workspace = Some(add(&store, &["app"])[0].clone());
    store.set_thread_meta(&first).unwrap();
    assert_eq!(known(), [first.clone(), second]);

    // One that says nothing has no record.
    first.draft.clear();
    store.set_thread_meta(&first).unwrap();
    assert_eq!(known()[0], first);
    first.options = None;
    store.set_thread_meta(&first).unwrap();
    assert_eq!(known()[0], first);
    first.queue.clear();
    for _ in 0..2 {
        store.set_thread_meta(&first).unwrap();
        assert_eq!(known().len(), 1);
    }
    for _ in 0..2 {
        store.remove_thread_meta(&ThreadId::new("b")).unwrap();
        assert_eq!(known(), []);
    }
}
