//! The database as the application uses it: in a file, by its public functions.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::path::{Path, PathBuf};
use std::{env, thread};

use db::Database;
use loadable::causes;
use paths::Directory;
use process::Environment;
use serde_json::json;
use tempfile::TempDir;

/// A folder of the test and the path of its database.
fn place() -> (TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("aigent.db");
    (folder, path)
}

#[test]
fn the_database_of_the_application_opens_in_its_home_folder() {
    let (folder, _path) = place();
    let home = folder.path().join("home");
    Directory::set_home(&home).unwrap();
    Database::open(&Directory::database_path().unwrap()).unwrap();
    assert!(home.join("aigent.db").is_file());
}

#[test]
fn a_file_that_is_no_database_is_told_and_stays() {
    let (_folder, path) = place();
    let content = "not a database ".repeat(1000);
    fs::write(&path, &content).unwrap();
    let error = Database::open(&path).err().unwrap();
    assert!(error.to_string().contains(&path.display().to_string()));
    assert!(causes(&error)[0].contains("not a database"), "{error:?}");
    assert_eq!(fs::read_to_string(&path).unwrap(), content);
}

#[test]
fn a_folder_that_is_not_there_is_told() {
    let (folder, _path) = place();
    let path = folder.path().join("nowhere/aigent.db");
    let error = Database::open(&path).err().unwrap();
    assert_ne!(causes(&error), [] as [std::string::String; 0]);
}

/// The variable with the path of the database for [`child_that_ends_at_once`].
const CHILD: &str = "AIGENT_TEST_DB_CHILD";

#[test]
#[ignore = "run in a child process"]
fn child_that_ends_at_once() {
    let Some(path) = env::var_os(CHILD) else {
        return;
    };
    let database = Database::open(Path::new(&path)).unwrap();
    database.set_state("a", &json!(1)).unwrap();
    // Nothing is dropped, the thread that writes is still there.
    std::process::exit(7);
}

#[test]
fn a_confirmed_write_survives_the_end_of_the_process() {
    let (_folder, path) = place();
    let output = Environment::inherited()
        .command(env::current_exe().unwrap())
        .args(["--exact", "child_that_ends_at_once", "--ignored"])
        .env(CHILD, &path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(7), "{output:?}");
    assert_eq!(
        Database::open(&path).unwrap().state("a").unwrap(),
        Some(json!(1))
    );
}

#[test]
fn writes_from_several_threads_all_arrive() {
    let (_folder, path) = place();
    let database = Database::open(&path).unwrap();
    thread::scope(|scope| {
        for thread in 0..8 {
            let database = database.clone();
            scope.spawn(move || {
                for number in 0..10 {
                    let key = format!("{thread}-{number}");
                    database.set_state(&key, &json!(number)).unwrap();
                    assert_eq!(database.state(&key).unwrap(), Some(json!(number)));
                }
            });
        }
    });
    let count: Result<usize, _> = database.read(|it| {
        it.query_row("SELECT count(*) FROM ui_state", [], |row| row.get(0))
    });
    assert_eq!(count.unwrap(), 80);
}
