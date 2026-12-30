//! The tasks of a Taskfile, with a script in place of the program `task`.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use backend::{LocalBackend, TaskProgram};
use domain::{Backend, ErrorKind, Feature};
use store::Store;

struct Test {
    backend: LocalBackend,
    cwd: PathBuf,
    folder: tempfile::TempDir,
}

fn start() -> Test {
    let folder = tempfile::tempdir().unwrap();
    paths::Directory::set_home(&folder.path().join("home")).unwrap();
    let cwd = folder.path().join("app");
    fs::create_dir(&cwd).unwrap();
    let store = Store::open(&folder.path().join("aigent.db")).unwrap();
    let program = TaskProgram {
        path: folder.path().join("task").display().to_string(),
        environment: HashMap::new(),
    };
    Test {
        backend: LocalBackend::new(store).with_tasks(program),
        cwd,
        folder,
    }
}

impl Test {
    /// Puts a script in place of the program `task`.
    fn program(&self, script: &str) {
        let path = self.folder.path().join("task");
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn tasks_are_those_the_program_lists() {
    let test = start();
    let tasks = || test.backend.tasks(&test.cwd);
    // Without a Taskfile the program is not needed.
    assert_eq!(tasks().unwrap(), domain::Listing::default());

    fs::write(test.cwd.join("Taskfile.yml"), "version: '3'\n").unwrap();
    let without = tasks().unwrap();
    assert_eq!(without.items, [] as [domain::TaskInfo; 0]);
    assert_eq!(without.problems.len(), 1, "it says what is missing");

    test.program(
        r#"[ "$*" = "--list --json --no-status" ] || exit 9
echo '{"tasks":[{"name":"docs:build","desc":"Build the docs","up_to_date":false}],"location":"x"}'"#,
    );
    let listed = tasks().unwrap();
    assert_eq!(listed.problems, []);
    assert_eq!(listed.items[0].name, "docs:build");
    assert_eq!(listed.items[0].description, "Build the docs");

    test.program("echo 'yaml: line 3' >&2; exit 104");
    let broken = tasks().unwrap_err();
    assert_eq!(broken.kind, ErrorKind::Failed);
    assert_eq!(broken.causes(), ["yaml: line 3"]);
}

#[test]
fn without_the_program_no_tasks_are_offered() {
    let folder = tempfile::tempdir().unwrap();
    paths::Directory::set_home(&folder.path().join("home")).unwrap();
    let store = Store::open(&folder.path().join("aigent.db")).unwrap();
    let backend = LocalBackend::new(store);
    assert!(!backend.offers(Feature::Tasks));
    let error = backend.tasks(Path::new("/")).unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotOffered);
}
