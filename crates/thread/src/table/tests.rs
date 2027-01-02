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
        unread: true,
        draft: "Fix the …\nžluťoučký 🦭".into(),
        created: Some(
            SystemTime::UNIX_EPOCH + Duration::from_millis(1_700_000_000_123),
        ),
        options: Some(json!({ "model": "opus" })),
        queue: vec![
            Waiting {
                text: "And \"then\"".into(),
                mode: SendMode::Now,
            },
            Waiting {
                text: "🦭".into(),
                mode: SendMode::AfterTurn,
            },
        ],
        profile: Some(ProfileId::new("Ultra")),
        config_dir: Some("/opt/claude".into()),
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
    table.set(&first).unwrap();
    assert_eq!(known()[0], first, "its conversation is in that folder");
    first.config_dir = None;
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
fn the_project_that_an_older_version_has_written_stays() {
    let (_folder, path) = place();
    let table = open(&path);
    let ids = add(&table, &["app"]);
    let mut thread = meta("a", &ids[0], "/code/app");
    table.set(&thread).unwrap();
    let sql = "UPDATE thread_meta SET project = 'invoices', placed = 1";
    let put = table.0.write(|it| Ok::<_, Error>(it.execute(sql, [])?));
    assert_eq!(put.unwrap(), 1);
    let project = || {
        let sql = "SELECT project FROM threads WHERE id = 'a'";
        let read = table
            .0
            .read(|it| it.query_row(sql, [], |it| it.get::<_, Option<String>>(0)));
        read.unwrap()
    };
    table.set(&thread).unwrap();
    assert_eq!(project(), Some("invoices".to_string()));
    // Nothing else is known of it any more.
    thread.unread = false;
    thread.draft.clear();
    thread.created = None;
    thread.options = None;
    thread.queue.clear();
    table.set(&thread).unwrap();
    assert_eq!(table.metas().unwrap(), [thread]);
    assert_eq!(project(), Some("invoices".to_string()));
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

#[test]
fn messages_from_before_the_ways_wait_for_the_end_of_all() {
    let (_folder, path) = place();
    let table = open(&path);
    let ids = add(&table, &["app"]);
    table.set(&meta("a", &ids[0], "/code/app")).unwrap();
    let old = json!(["one", "two\nlines"]).to_string();
    table
        .0
        .write(move |it| {
            it.execute("UPDATE thread_meta SET queue = ?1", [old])?;
            Ok::<_, Error>(())
        })
        .unwrap();
    let waiting = |text: &str| Waiting {
        text: text.into(),
        mode: SendMode::WhenDone,
    };
    let queue = table.metas().unwrap().remove(0).queue;
    assert_eq!(queue, [waiting("one"), waiting("two\nlines")]);
}
