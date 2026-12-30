//! The store as the application uses it: over a file, by its public functions.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use domain::{ErrorKind, ProjectId, ThreadId, WorkspaceId};
use serde_json::json;
use store::{Store, ThreadMeta, WorktreeRow};
use tempfile::TempDir;
use workspace::{LocalStore, Store as _};

/// A folder of the test and the path of its database.
fn place() -> (TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("aigent.db");
    (folder, path)
}

fn workspaces(store: &Store) -> LocalStore {
    LocalStore::new(store.database().clone())
}

/// Workspaces of these names, each in the folder `/code/<name>`.
fn add(store: &Store, names: &[&str]) -> Vec<WorkspaceId> {
    let add = |name: &&str| {
        let cwd = Path::new("/code").join(name);
        workspaces(store).add_as(name, &cwd).unwrap().id
    };
    names.iter().map(add).collect()
}

fn meta(thread: &str, workspace: &WorkspaceId, cwd: &str) -> ThreadMeta {
    ThreadMeta {
        thread: ThreadId::new(thread),
        workspace: Some(workspace.clone()),
        cwd: cwd.into(),
        project: None,
        is_placed: false,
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
    workspaces(&store).remove(&ids[0]).unwrap();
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

#[test]
fn projects_have_one_name_each_and_outlive_their_workspace() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    let ids = add(&store, &["app"]);
    let main = Path::new("/code/app");
    let first = store.add_project(main, "Invoices", "All of them").unwrap();
    let second = store.add_project(main, "Returns", "").unwrap();
    assert_ne!(first.id, second.id);
    let again = store.add_project(main, "INVOICES", "").unwrap_err();
    assert_eq!(again.kind, ErrorKind::Refused);
    let taken = store.rename_project(&second.id, "invoices").unwrap_err();
    assert_eq!(taken.kind, ErrorKind::Refused);
    // Only the size of its letters is another.
    store.rename_project(&first.id, "invoices").unwrap();
    // Another workspace can have the same one.
    store
        .add_project(Path::new("/code/b"), "Invoices", "")
        .unwrap();
    store
        .describe_project(&second.id, "What came back")
        .unwrap();
    store.set_project_archived(&second.id, true).unwrap();

    workspaces(&store).remove(&ids[0]).unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    let rows = store.projects(main).unwrap();
    let shown: Vec<_> = rows
        .iter()
        .map(|it| (it.name.as_str(), it.description.as_str(), it.archived))
        .collect();
    let expected = [
        ("invoices", "All of them", false),
        ("Returns", "What came back", true),
    ];
    assert_eq!(shown, expected);
    assert_eq!(store.project(&first.id).unwrap(), rows[0]);

    let nobody = ProjectId::new("nobody");
    for result in [
        store.rename_project(&nobody, "a"),
        store.describe_project(&nobody, "a"),
        store.set_project_archived(&nobody, true),
        store.project(&nobody).map(drop),
    ] {
        assert_eq!(result.unwrap_err().kind, ErrorKind::NotFound);
    }
}

#[test]
fn the_folder_of_a_worktree_keeps_its_project() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    let main = Path::new("/code/app");
    let project = store.add_project(main, "Invoices", "").unwrap().id;
    let mut row = WorktreeRow {
        cwd: "/code/app-invoices".into(),
        main: main.into(),
        project: None,
    };
    store.set_worktree_folder(&row).unwrap();
    assert_eq!(store.worktree_folders(main).unwrap(), [row.clone()]);
    row.project = Some(project);
    store.set_worktree_folder(&row).unwrap();
    assert_eq!(store.worktree_folders(main).unwrap(), [row.clone()]);
    assert_eq!(store.worktree_folders(Path::new("/code")).unwrap(), []);
    // Another workspace over the same repository does not take it away.
    store
        .keep_worktree_folder(&row.cwd, Path::new("/code"))
        .unwrap();
    assert_eq!(store.worktree_folders(main).unwrap(), [row.clone()]);
    for _ in 0..2 {
        store.forget_worktree_folder(&row.cwd).unwrap();
        assert_eq!(store.worktree_folders(main).unwrap(), []);
    }
}

#[test]
fn a_thread_that_was_put_somewhere_has_a_record_also_without_a_project() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    let ids = add(&store, &["app"]);
    let mut thread = ThreadMeta {
        project: Some(ProjectId::new("invoices")),
        is_placed: true,
        unread: false,
        draft: String::new(),
        created: None,
        options: None,
        queue: Vec::new(),
        ..meta("a", &ids[0], "/code/app")
    };
    store.set_thread_meta(&thread).unwrap();
    assert_eq!(store.thread_metas().unwrap(), [thread.clone()]);
    thread.project = None;
    store.set_thread_meta(&thread).unwrap();
    assert_eq!(store.thread_metas().unwrap(), [thread.clone()]);
    thread.is_placed = false;
    store.set_thread_meta(&thread).unwrap();
    assert_eq!(store.thread_metas().unwrap(), []);
}
