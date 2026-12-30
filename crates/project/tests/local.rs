//! The projects as the application uses them: over a database in a file.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::path::Path;

use db::Database;
use project::{Error, LocalStore, ProjectId, Store};

const MAIN: &str = "/code/app";

fn open(folder: &Path) -> LocalStore {
    LocalStore::new(Database::open(&folder.join("aigent.db")).unwrap())
}

#[test]
fn they_have_one_name_each_and_are_there_after_the_next_start() {
    let folder = tempfile::tempdir().unwrap();
    let store = open(folder.path());
    let main = Path::new(MAIN);
    let mut changed = store.changed();
    let first = store.add(main, " Invoices ", " All of them ").unwrap();
    let second = store.add(main, "Returns", "").unwrap();
    assert_eq!(
        (first.name.as_str(), first.description.as_str()),
        ("Invoices", "All of them")
    );
    assert_ne!(first.id, second.id);
    for taken in [
        store.add(main, "INVOICES", "").unwrap_err(),
        store.rename(&second.id, "invoices").unwrap_err(),
    ] {
        assert!(matches!(taken, Error::Taken(_)), "{taken}");
    }
    for nameless in [
        store.add(main, " ", "").unwrap_err(),
        store.rename(&second.id, " ").unwrap_err(),
    ] {
        assert_eq!(nameless.to_string(), "A project needs a name");
    }
    // Only the size of its letters is another.
    store.rename(&first.id, "invoices").unwrap();
    // Another workspace can have the same one.
    store.add(Path::new("/code/b"), "Invoices", "").unwrap();
    store.describe(&second.id, "What came back").unwrap();
    store.set_archived(&second.id, true).unwrap();
    let told = std::iter::from_fn(|| changed.try_recv().ok()).count();
    assert_eq!(told, 6, "what was refused is no change");

    let next = open(folder.path());
    let projects = next.list(main).unwrap();
    let shown: Vec<_> = projects
        .iter()
        .map(|it| (it.name.as_str(), it.description.as_str(), it.archived))
        .collect();
    let expected = [
        ("invoices", "All of them", false),
        ("Returns", "What came back", true),
    ];
    assert_eq!(shown, expected);
    assert_eq!(next.find(&first.id).unwrap(), projects[0]);
}

#[test]
fn an_unknown_one_is_told() {
    let folder = tempfile::tempdir().unwrap();
    let store = open(folder.path());
    let nobody = ProjectId::new("nobody");
    for error in [
        store.rename(&nobody, "a").unwrap_err(),
        store.describe(&nobody, "a").unwrap_err(),
        store.set_archived(&nobody, true).unwrap_err(),
        store.find(&nobody).unwrap_err(),
    ] {
        assert!(matches!(error, Error::Unknown(_)), "{error}");
    }
}
