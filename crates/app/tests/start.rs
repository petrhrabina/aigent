//! The start of the binary, as far as it goes without a window.

#![cfg(not(feature = "mock"))]

use std::{fs, process::Command};

/// The package that brings the real backend takes this away.
#[test]
fn without_a_backend_it_says_so_in_the_log_and_ends() {
    let home = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_aigent"))
        .env("AIGENT_HOME", home.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let problems = home.path().join("logs/problems.jsonl");
    let problems = fs::read_to_string(problems).unwrap();
    assert!(problems.contains("no backend yet"), "{problems}");
}
