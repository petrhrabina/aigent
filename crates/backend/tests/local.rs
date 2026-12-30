//! The backend over real folders: what it answers.

use backend::LocalBackend;
use db::Database;

#[test]
fn what_nobody_has_asked_for_is_not_offered() {
    let folder = tempfile::tempdir().unwrap();
    let store = Database::open(&folder.path().join("aigent.db")).unwrap();
    let backend = LocalBackend::new(store);
    assert!(backend.workflows().is_none());
    assert!(backend.conversations().is_none());
}
