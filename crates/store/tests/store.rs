//! The store as the application uses it: over a file, by its public functions.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use db::Changed;
use domain::{ProjectId, ThreadId, WorkspaceId};
use serde_json::json;
use store::{Store, ThreadMeta};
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

#[test]
fn pages_hear_of_a_thread_only_when_they_can_see_the_change() {
    let (_folder, path) = place();
    let store = Store::open(&path).unwrap();
    let ids = add(&store, &["shop"]);
    let heard = Arc::new(Mutex::new(Vec::new()));
    let listener = heard.clone();
    store
        .database()
        .on_changed(move |it| listener.lock().unwrap().push(it.clone()));
    let news = || std::mem::take(&mut *heard.lock().unwrap());
    let change = [Changed::everywhere(["threads".to_string()])];

    let mut meta = meta("t", &ids[0], "/code/shop");
    store.set_thread_meta(&meta).unwrap();
    assert_eq!(news(), change);
    // No page can see a draft.
    meta.draft = "ab".into();
    store.set_thread_meta(&meta).unwrap();
    assert_eq!(news(), []);
    store.remove_thread_meta(&meta.thread).unwrap();
    assert_eq!(news(), change);
}
