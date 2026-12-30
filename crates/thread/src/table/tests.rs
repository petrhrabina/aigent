//! What is known of the threads, in the database.

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::json;
use tempfile::TempDir;
use workspace::{LocalStore, Store as _};

use super::*;

/// A folder of the test and the path of its database.
fn place() -> (TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("aigent.db");
    (folder, path)
}

fn open(path: &Path) -> Table {
    Table(Database::open(path).unwrap())
}

fn workspaces(table: &Table) -> LocalStore {
    LocalStore::new(table.0.clone())
}

/// Workspaces of these names, each in the folder `/code/<name>`.
fn add(table: &Table, names: &[&str]) -> Vec<WorkspaceId> {
    let add = |name: &&str| {
        let cwd = Path::new("/code").join(name);
        workspaces(table).add_as(name, &cwd).unwrap().id
    };
    names.iter().map(add).collect()
}

fn meta(thread: &str, workspace: &WorkspaceId, cwd: &str) -> Meta {
    Meta {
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
    let table = open(&path);
    let ids = add(&table, &["app", "other"]);
    let mut first = meta("a", &ids[0], "/code/app");
    let second = meta("b", &ids[1], "/code/other");
    table.set(&first).unwrap();
    table.set(&second).unwrap();
    first.unread = false;
    first.created = None;
    table.set(&first).unwrap();
    drop(table);

    let table = open(&path);
    let known = || table.metas().unwrap();
    assert_eq!(known(), [first.clone(), second.clone()]);

    // Nothing that was written is lost with the workspace.
    workspaces(&table).remove(&ids[0]).unwrap();
    first.workspace = None;
    assert_eq!(known(), [first.clone(), second.clone()]);
    // A workspace that went away meanwhile is no error.
    first.workspace = Some(ids[0].clone());
    table.set(&first).unwrap();
    assert_eq!(known()[0].workspace, None);
    first.workspace = Some(add(&table, &["app"])[0].clone());
    table.set(&first).unwrap();
    assert_eq!(known(), [first.clone(), second]);

    // One that says nothing has no record.
    first.draft.clear();
    table.set(&first).unwrap();
    assert_eq!(known()[0], first);
    first.options = None;
    table.set(&first).unwrap();
    assert_eq!(known()[0], first);
    first.queue.clear();
    for _ in 0..2 {
        table.set(&first).unwrap();
        assert_eq!(known().len(), 1);
    }
    for _ in 0..2 {
        table.remove(&ThreadId::new("b")).unwrap();
        assert_eq!(known(), []);
    }
}

#[test]
fn a_thread_that_was_put_somewhere_has_a_record_also_without_a_project() {
    let (_folder, path) = place();
    let table = open(&path);
    let ids = add(&table, &["app"]);
    let mut thread = Meta {
        project: Some(ProjectId::new("invoices")),
        is_placed: true,
        unread: false,
        draft: String::new(),
        created: None,
        options: None,
        queue: Vec::new(),
        ..meta("a", &ids[0], "/code/app")
    };
    table.set(&thread).unwrap();
    assert_eq!(table.metas().unwrap(), [thread.clone()]);
    thread.project = None;
    table.set(&thread).unwrap();
    assert_eq!(table.metas().unwrap(), [thread.clone()]);
    thread.is_placed = false;
    table.set(&thread).unwrap();
    assert_eq!(table.metas().unwrap(), []);
}

#[test]
fn pages_hear_of_a_thread_only_when_they_can_see_the_change() {
    let (_folder, path) = place();
    let table = open(&path);
    let ids = add(&table, &["shop"]);
    let heard = Arc::new(Mutex::new(Vec::new()));
    let listener = heard.clone();
    table
        .0
        .on_changed(move |it| listener.lock().unwrap().push(it.clone()));
    let news = || std::mem::take(&mut *heard.lock().unwrap());
    let change = [Changed::everywhere(["threads".to_string()])];

    let mut meta = meta("t", &ids[0], "/code/shop");
    table.set(&meta).unwrap();
    assert_eq!(news(), change);
    // No page can see a draft.
    meta.draft = "ab".into();
    table.set(&meta).unwrap();
    assert_eq!(news(), []);
    table.remove(&meta.thread).unwrap();
    assert_eq!(news(), change);
}
