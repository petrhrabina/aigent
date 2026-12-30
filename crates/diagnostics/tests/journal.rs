#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::path::Path;
use std::{fs, panic};

use diagnostics::{ACTION, capture};
use serde_json::{Value, json};

fn lines(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn problem_carries_everything_that_led_to_it() {
    let capture = capture("problem");
    capture.diagnostics.set_state(json!({ "page": "Overview" }));
    tracing::info!(target: ACTION, workspace = "shop", "select workspace");

    let cause = std::io::Error::other("the disk is gone");
    let span = tracing::info_span!(target: "aigent::backend", "backend", operation = "threads");
    span.in_scope(|| {
        tracing::error!(target: "aigent::backend", error = &cause as &dyn std::error::Error, "failed");
    });
    tracing::warn!(target: "some_library", count = 3, "careful");
    tracing::debug!(target: "some_library", "not interesting");

    let problems = lines(&capture.folder().join("problems.jsonl"));
    assert_eq!(problems.len(), 2);
    let error = &problems[0];
    assert_eq!(error["level"], "ERROR");
    assert_eq!(error["error"], json!(["the disk is gone"]));
    assert_eq!(error["state"]["page"], "Overview");
    assert_eq!(error["actions"][0]["message"], "select workspace");
    assert_eq!(error["actions"][0]["fields"]["workspace"], "shop");
    assert_eq!(error["log"].as_array().unwrap().len(), 1);
    assert_eq!(error["spans"][0]["fields"]["operation"], "threads");
    assert!(error["spans"][0]["elapsed_ms"].is_number());
    assert!(error["at"].as_str().unwrap().contains("journal.rs"));
    for key in ["time", "thread", "run", "target"] {
        assert!(error[key].is_string(), "{key}");
    }
    assert_eq!(problems[1]["fields"]["count"], 3);

    // Debug messages of libraries are not written at all, the first line is the start of the run.
    assert_eq!(lines(capture.diagnostics.run_file()).len(), 4);
}

#[test]
fn the_same_problem_is_only_counted() {
    let capture = capture("repeated");
    for _ in 0..5 {
        tracing::warn!(target: "aigent", "again");
    }
    let file = capture.folder().join("problems.jsonl");
    assert_eq!(lines(&file).len(), 1);
    assert_eq!(capture.diagnostics.problems()[0].repeated, 4);

    capture.diagnostics.finish();
    let last = lines(&file).pop().unwrap();
    assert_eq!(
        (&last["kind"], &last["repeated"]),
        (&json!("repeated"), &json!(4))
    );
    let run = lines(capture.diagnostics.run_file());
    assert_eq!(run.last().unwrap()["message"], "the run ended");
}

#[test]
fn expected_warning_stays_only_in_the_file_of_the_run() {
    let capture = capture("expected");
    tracing::warn!(target: "gpui::text_system", "the font is not installed");
    assert!(capture.diagnostics.problems().is_empty());
    assert_eq!(lines(capture.diagnostics.run_file()).len(), 2);
    // An error from the same place is a problem.
    tracing::error!(target: "gpui::text_system", "the text cannot be drawn");
    capture.expect_errors(&["cannot be drawn"]);
}

#[test]
fn panic_is_written_with_its_backtrace() {
    let capture = capture("panic");
    capture.diagnostics.set_state(json!({ "page": "Workflow" }));
    capture.diagnostics.install_panic_hook();
    let result = panic::catch_unwind(|| panic!("the index is out of range"));
    assert!(result.is_err());

    let problems = capture.diagnostics.problems();
    let record = &problems[0].record;
    assert_eq!(problems[0].level(), "PANIC");
    assert_eq!(record["message"], "the index is out of range");
    assert_eq!(record["state"]["page"], "Workflow");
    assert!(record["at"].as_str().unwrap().contains("journal.rs"));
    assert!(record["backtrace"].as_str().unwrap().len() > 100);
    capture.expect_errors(&["the index is out of range"]);
}
