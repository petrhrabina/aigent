//! The journal of errors: what it tells of an error, so that its cause can be found.

use std::path::Path;

use serde_json::Value;

use crate::{
    driver::{Fixture, Lapce, has_node},
    tests::{open_confirmed, show_messages},
    threads::fixture,
};

/// The errors in the journal of the profile, the oldest first.
pub fn journal(profile: &Path) -> Vec<Value> {
    let Ok(files) = std::fs::read_dir(profile.join("errors")) else {
        return Vec::new();
    };
    let text: String = files
        .flatten()
        .map(|file| std::fs::read_to_string(file.path()).unwrap())
        .collect();
    let lines = text
        .split_inclusive('\n')
        .filter(|line| line.ends_with('\n'));
    lines
        .map(|line| serde_json::from_str(line).expect("a line of JSON"))
        .collect()
}

/// Waits for the error whose message has `part` in it.
fn error(lapce: &mut Lapce, part: &'static str) -> Value {
    let profile = lapce.fixture.profile().to_path_buf();
    let find = move || {
        let of = |error: &Value| error["message"].as_str().unwrap().contains(part);
        journal(&profile).into_iter().find(of)
    };
    lapce.wait_until(&format!("{part:?} in the journal"), || find().is_some());
    find().unwrap()
}

pub fn an_error_the_user_sees_tells_what_there_was() {
    let files = Fixture::new().file("a.txt", "one\n").file("b.txt", "two\n");
    let mut lapce = Lapce::start(files);
    open_confirmed(&mut lapce, "a.txt");
    open_confirmed(&mut lapce, "b.txt");
    lapce.type_text("not for everyone");
    lapce.run_command("Toggle Search Focus");
    show_messages(&mut lapce, &["it broke"]);
    let error = error(&mut lapce, "it broke");
    assert_eq!(error["kind"], "shown", "{error:#}");
    assert_eq!(error["title"], "Said");
    assert!(error["state_missing"].is_null() && error["state_from"].is_null());

    let tab = &error["state"]["windows"][0]["tabs"][0];
    assert_eq!(
        tab["folder"].as_str().map(Path::new),
        Some(lapce.fixture.workspace())
    );
    assert!(
        tab["focus"].as_str().unwrap().contains("Search"),
        "{error:#}"
    );
    let editor = &tab["active_editor"];
    assert!(editor["file"].as_str().unwrap().ends_with("b.txt"));
    assert_eq!(editor["is_saved"], false);
    let layout = tab["layout"].to_string();
    assert!(
        layout.contains("a.txt") && layout.contains("b.txt"),
        "{layout}"
    );
    assert!(tab["layout"]["panel"]["size"].is_object(), "{layout}");

    let actions = error["actions"].to_string();
    assert!(
        actions.contains("command: toggle_search_focus"),
        "{actions}"
    );
    assert!(actions.contains("b.txt"), "{actions}");
    let all = error.to_string();
    assert!(!all.contains("not for everyone"), "{error:#}");
}

pub fn an_error_in_the_log_is_told_once_while_it_repeats() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "one\n"));
    lapce.settle();
    lapce.expect_logged_error("a test's error");
    lapce.with_app(|_| {
        for _ in 0..5 {
            tracing::error!(target: "lapce::test", number = 7, "a test's error");
        }
    });
    let error = error(&mut lapce, "a test's error number=7");
    assert_eq!(
        (&error["kind"], &error["level"]),
        (&"log".into(), &"ERROR".into())
    );
    assert!(
        error["at"].as_str().unwrap().contains("errors.rs:"),
        "{error:#}"
    );
    assert!(error["log"].as_array().unwrap().len() > 3, "{error:#}");
    // Written after the others were seen.
    show_messages(&mut lapce, &["it broke"]);
    self::error(&mut lapce, "it broke");
    let all = journal(lapce.fixture.profile());
    let of_test = all.iter().filter(|error| error["target"] == "lapce::test");
    assert_eq!(of_test.count(), 1);
}

pub fn an_agent_that_does_not_start_is_an_error() {
    let fixture = fixture(|_| Default::default())
        .only_settings("[bridge]\ncommand = '/no/such/bridge'\n");
    let mut lapce = Lapce::start(fixture);
    lapce.run_command("Toggle Agent Focus");
    lapce.wait_for("the failure", |o| has_node(o, "Button \"Retry\""));
    let error = error(&mut lapce, "/no/such/bridge");
    assert_eq!(error["title"], "Agent", "{error:#}");
}

pub fn the_journal_is_opened_by_a_command() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "one\n"));
    show_messages(&mut lapce, &["it broke"]);
    error(&mut lapce, "it broke");
    lapce.run_command("Open Error Log");
    lapce.wait_for("its tab", |o| o.contains("Tab \"errors-"));
    let text = lapce.snapshot();
    assert!(text.contains("it broke"), "{text}");
}
