//! The tasks of a Taskfile, with a script in place of the program `task`.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use process::Environment;
use taskfile::{Error, LocalTasks, Tasks};

struct Test {
    tasks: LocalTasks,
    folder: tempfile::TempDir,
}

fn start() -> Test {
    let folder = tempfile::tempdir().unwrap();
    let program = folder.path().join("task");
    Test {
        tasks: LocalTasks::new(program, Environment::inherited()),
        folder,
    }
}

impl Test {
    fn cwd(&self) -> &Path {
        self.folder.path()
    }

    /// Puts a script in place of the program `task`.
    fn program(&self, script: &str) -> PathBuf {
        let path = self.cwd().join("task");
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }
}

#[test]
fn tasks_are_those_the_program_lists() {
    let test = start();
    let tasks = || test.tasks.tasks(test.cwd());
    // Without a Taskfile the program is not needed.
    let none = tasks().unwrap();
    assert_eq!((none.items.len(), none.problems.len()), (0, 0));

    fs::write(test.cwd().join("Taskfile.yml"), "version: '3'\n").unwrap();
    let without = tasks().unwrap();
    assert_eq!(without.items, []);
    assert!(matches!(without.problems[..], [Error::NoProgram]));

    test.program(
        r#"[ "$*" = "--list --json --no-status" ] || exit 9
echo '{"tasks":[{"name":"docs:build","desc":"Build the docs","up_to_date":false}],"location":"x"}'"#,
    );
    let listed = tasks().unwrap();
    assert_eq!(listed.problems.len(), 0);
    assert_eq!(listed.items[0].name, "docs:build");
    assert_eq!(listed.items[0].description, "Build the docs");

    test.program("echo 'yaml: line 3' >&2; exit 104");
    let broken = tasks().unwrap_err();
    assert_eq!(loadable::causes(&broken), ["yaml: line 3"]);
}

/// An application started from the Finder has not the `PATH` of the user.
#[test]
fn the_program_is_looked_for_in_the_environment_of_the_user() {
    let test = start();
    fs::write(test.cwd().join("Taskfile.yml"), "version: '3'\n").unwrap();
    test.program(r#"echo '{"tasks":[]}'"#);
    let path = ("PATH".into(), test.cwd().into());
    let tasks = LocalTasks::new("task", Environment::with([path]));
    assert_eq!(tasks.tasks(test.cwd()).unwrap().problems.len(), 0);
}
