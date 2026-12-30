//! What the build script says of a program that is not of the sources beside it.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[path = "../build/sources.rs"]
#[expect(
    clippy::disallowed_methods,
    reason = "it is a part of the build script"
)]
mod sources;

use std::path::Path;

use process::Environment;
use sources::difference;
use tempfile::{TempDir, tempdir};

/// A project whose program was built from what is in it.
fn built() -> TempDir {
    let folder = tempdir().unwrap();
    let write =
        |name: &str, text: &str| fs::write(folder.path().join(name), text).unwrap();

    fs::create_dir(folder.path().join("src")).unwrap();
    fs::create_dir(folder.path().join("dist")).unwrap();
    write("package.json", r#"{ "version": "1.0.0" }"#);
    write("bun.lock", "{}");
    write("src/main.ts", "run();");
    write("src/rpc.ts", "read();");
    sum(folder.path());

    folder
}

/// As the task does it.
fn sum(project: &Path) {
    let output = Environment::inherited()
        .command("sh")
        .args(["-c", "shasum -a 256 src/*.ts package.json bun.lock"])
        .current_dir(project)
        .output()
        .unwrap();

    fs::write(project.join(sources::SUMS), output.stdout).unwrap();
}

#[test]
fn a_program_of_these_sources_is_taken() {
    let project = built();

    // It is no source.
    fs::write(project.path().join("src/notes.md"), "a note").unwrap();

    assert_eq!(difference(project.path()).unwrap(), None);
}

#[test]
fn a_program_that_is_missing_or_older_is_refused() {
    let project = built();
    let at = |name: &str| project.path().join(name);
    let said = || difference(project.path()).unwrap().unwrap();

    fs::write(at("src/main.ts"), "run(1);").unwrap();
    assert_eq!(said(), "src/main.ts has changed since");

    sum(project.path());
    fs::write(at("package.json"), r#"{ "version": "1.0.1" }"#).unwrap();
    assert_eq!(said(), "package.json has changed since");

    sum(project.path());
    fs::write(at("src/new.ts"), "").unwrap();
    assert_eq!(said(), "src/new.ts has changed since");

    fs::remove_file(at("src/new.ts")).unwrap();
    fs::remove_file(at("src/rpc.ts")).unwrap();
    assert_eq!(said(), "src/rpc.ts is gone since");

    fs::remove_file(at(sources::SUMS)).unwrap();
    assert_eq!(said(), "it was not built yet");
}
