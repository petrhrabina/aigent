//! The Workflows panel when it is refused, asked back or left alone: each action with its No, a
//! server that is not there, the history by pages.

use serde_json::{Value, json};

use crate::{
    driver::has_node,
    workflows::{Bench, in_group, run},
};

const ALL: &str = "agent,docs,workflow";

fn refused(message: &str) -> Value {
    json!({ "error": { "code": -32002, "message": message } })
}

fn no_requests(bench: &Bench, method: &str) {
    assert_eq!(bench.asked(method), Vec::<Value>::new(), "{method}");
}

pub fn a_question_that_is_answered_with_no_sends_nothing() {
    let mut bench = Bench::start();
    bench.click("Button \"Runs of SHOP-12\"");
    bench.click("Button \"Start a workflow for SHOP-12\"");
    bench.click("Button \"Start the workflow\"");
    bench.lapce.wait_for("the question", |o| {
        has_node(o, "AlertDialog \"Start Review for SHOP-12?\"")
    });
    bench.lapce.click_node("Label value=\"Cancel\"");
    bench
        .lapce
        .wait_for("no question", |o| !has_node(o, "AlertDialog"));
    no_requests(&bench, "workflow/start");
    // The choice is still there, and can be closed.
    bench.click("Button \"Close the choice\"");
    assert!(!has_node(
        &bench.lapce.snapshot(),
        "Button \"Start the workflow\""
    ));

    bench.click("Button \"Archive task SHOP-12\"");
    bench.lapce.wait_for("the question", |o| {
        has_node(o, "AlertDialog \"Archive SHOP-12?\"")
    });
    bench.lapce.click_node("Label value=\"Cancel\"");
    bench
        .lapce
        .wait_for("no question", |o| !has_node(o, "AlertDialog"));
    no_requests(&bench, "workflow/archiveTask");

    bench.start_a_run_of_an_open_task();
    bench.click("Button \"Stop Review of SHOP-12\"");
    bench.lapce.wait_for("the question", |o| {
        has_node(o, "AlertDialog \"Stop Review of SHOP-12?\"")
    });
    bench.lapce.click_node("Label value=\"Cancel\"");
    bench
        .lapce
        .wait_for("no question", |o| !has_node(o, "AlertDialog"));
    no_requests(&bench, "workflow/cancel");
    assert!(in_group(
        &bench.lapce.snapshot(),
        "Running now",
        "Label value=\"running\""
    ));
}

pub fn a_refused_start_keeps_the_choice() {
    let mut bench = Bench::start();
    let why = "Another run goes on.";
    bench.answer(&json!({ "workflow/start": refused(why) }));
    bench.click("Button \"Runs of SHOP-12\"");
    bench.click("Button \"Start a workflow for SHOP-12\"");
    bench.click("Button \"Model Opus\"");
    bench.click("Button \"Start the workflow\"");
    bench
        .lapce
        .wait_for("the question", |o| has_node(o, "AlertDialog"));
    bench.lapce.click_node("Label value=\"Start the Run\"");
    let outline = bench.lapce.wait_for("why not", |o| {
        let label = format!("Label value=\"It cannot start now: {why}");
        in_group(o, "Start for SHOP-12", &label)
    });
    assert!(!has_node(&outline, "Group \"Running now\""), "{outline}");

    bench.answer(&json!({}));
    bench.click("Button \"Start the workflow\"");
    bench
        .lapce
        .wait_for("the question", |o| has_node(o, "AlertDialog"));
    bench.lapce.click_node("Label value=\"Start the Run\"");
    let outline = bench.lapce.wait_for("the run", |o| {
        in_group(o, "Running now", "Label value=\"running\"")
    });
    assert!(!outline.contains(why), "{outline}");
    let sent = json!({ "workflow": "review", "task": "SHOP-12", "model": "opus" });
    assert_eq!(bench.asked("workflow/start"), [sent.clone(), sent]);
}

pub fn a_run_and_a_task_are_archived() {
    let mut bench = Bench::start();
    bench.start_a_run();
    bench.tell("workflow/changed", json!({ "run": run("done") }));
    let archive = "Button \"Archive Review of SHOP-12\"";
    bench.lapce.wait_for("its end", |o| has_node(o, archive));
    bench.answer(&json!({ "workflow/archive": refused("Not now") }));
    bench.click(archive);
    bench.lapce.wait_for("why not", |o| {
        in_group(o, "Task SHOP-12", "Label value=\"Not now\"")
    });
    bench.answer(&json!({}));
    bench.click(archive);
    let outline = bench.lapce.wait_for("it is archived", |o| {
        !has_node(o, archive) && !o.contains("Not now")
    });
    assert!(
        !has_node(&outline, "AlertDialog"),
        "it can be started again"
    );
    assert_eq!(
        bench.asked("workflow/archive"),
        [json!({ "run": "run-9" }), json!({ "run": "run-9" })]
    );

    bench.click("Button \"Archive task SHOP-12\"");
    bench
        .lapce
        .wait_for("the question", |o| has_node(o, "AlertDialog"));
    bench.lapce.click_node("Label value=\"Archive the Task\"");
    bench.wait_until_asked("workflow/archiveTask");
    assert_eq!(
        bench.asked("workflow/archiveTask"),
        [json!({ "task": "SHOP-12" })]
    );
}

pub fn the_board_is_synced_and_a_task_prepared() {
    let mut bench = Bench::start();
    bench.answer(&json!({ "workflow/board": refused("Asana does not answer") }));
    bench.click("Button \"Sync Board\"");
    bench
        .lapce
        .wait_for("why not", |o| o.contains("Asana does not answer"));
    let before = bench.asked("workflow/tasks").len();
    bench.answer(&json!({}));
    bench.click("Button \"Sync Board\"");
    bench
        .lapce
        .wait_for("no error", |o| !o.contains("Asana does not answer"));
    let synced = json!({ "action": "sync" });
    assert_eq!(bench.asked("workflow/board"), [synced.clone(), synced]);
    assert!(bench.asked("workflow/tasks").len() >= before);

    // Preparing goes on until the bridge tells how it ended.
    bench.click("Button \"Runs of SHOP-13\"");
    bench.click("Button \"Prepare SHOP-13\"");
    bench.wait_until_asked("workflow/prepare");
    let task = |preparation: Value| {
        json!({ "task": {
            "key": "SHOP-13", "title": "Add a filter", "state": "New",
            "route": "/tasks/SHOP-13", "preparation": preparation,
        }})
    };
    bench.tell(
        "workflow/taskChanged",
        task(json!({ "state": "failed", "error": "There is no merge request" })),
    );
    bench.lapce.wait_for("how it ended", |o| {
        in_group(
            o,
            "Task SHOP-13",
            "Label value=\"There is no merge request\"",
        )
    });
    bench.tell(
        "workflow/taskChanged",
        task(json!({ "state": "ready", "at": "2026-07-01T08:55:00.000Z" })),
    );
    bench
        .lapce
        .wait_for("it is ready", |o| !o.contains("There is no merge request"));
}

pub fn the_history_is_read_by_pages() {
    let mut bench = Bench::start();
    let listed = |outline: &str| outline.matches("Group \"Run Review of ").count();
    for n in 0..45 {
        let mut old = run("done");
        old["id"] = json!(format!("old-{n}"));
        old["task"] = json!(format!("SHOP-{}", 100 + n));
        old["startedAt"] = json!(format!("2026-06-01T10:{n:02}:00.000Z"));
        bench.tell("workflow/changed", json!({ "run": old }));
    }
    // Then they are read, not told one by one.
    bench.tell("workflow/connection", json!({ "connected": false }));
    bench
        .lapce
        .wait_for("no server", |o| has_node(o, "Alert \"Connection lost\""));
    bench.tell("workflow/connection", json!({ "connected": true }));
    bench
        .lapce
        .wait_for("the server", |o| !has_node(o, "Alert \"Connection lost\""));
    bench.click("Button \"History\"");
    let outline = bench.lapce.wait_for("the first page", |o| {
        has_node(o, "Button \"Show Older Runs\"")
    });
    let first = listed(&outline);
    bench.click("Button \"Show Older Runs\"");
    let outline = bench.lapce.wait_for("the end", |o| {
        !has_node(o, "Button \"Show Older Runs\"") && listed(o) > first
    });
    let last = bench.asked("workflow/runs").pop().unwrap();
    assert_eq!(last, json!({ "limit": 30, "cursor": "30" }));
    assert!(outline.contains("SHOP-100"), "{outline}");

    // The filter looks into the runs that were read.
    bench.click("TextInput \"Filter runs\"");
    bench.lapce.type_text("shop-117");
    bench.lapce.wait_for("the one", |o| listed(o) == 1);
    bench.lapce.type_text("x");
    bench.lapce.wait_for("none", |o| {
        o.contains("No run that has been read matches the filter.")
    });
}

pub fn each_view_of_the_board_is_read() {
    let mut bench = Bench::start();
    for (button, view) in [("Backlog", "backlog"), ("Archive", "archive")] {
        bench.click(&format!("Button \"{button}\""));
        bench.lapce.settle();
        let last = bench.asked("workflow/tasks").pop().unwrap();
        assert_eq!(last["view"], view);
    }
}

pub fn a_server_that_is_not_there_at_the_start_is_told() {
    let why = "The server of Builders does not run";
    let error = json!({ "error": { "code": -32000, "message": why } });
    let mut bench = Bench::before_the_tasks(
        ALL,
        &json!({ "workflow/tasks": error, "workflow/runs": error, "workflow/list": error }),
    );
    bench
        .lapce
        .wait_for("why there are no tasks", |o| o.contains(why));
    bench.answer(&json!({}));
    bench.click("Button \"Try Again\"");
    bench
        .lapce
        .wait_for("the tasks", |o| has_node(o, "Group \"Task SHOP-13\""));
    assert!(!bench.lapce.snapshot().contains(why));
}

pub fn a_server_that_goes_in_the_middle_of_an_action_ends_it() {
    let mut bench = Bench::start();
    bench.start_a_run();
    bench.answer(&json!({ "workflow/cancel": "wait" }));
    bench.click("Button \"Stop Review of SHOP-12\"");
    bench
        .lapce
        .wait_for("the question", |o| has_node(o, "AlertDialog"));
    bench.lapce.click_node("Label value=\"Stop the Run\"");
    bench
        .lapce
        .wait_for("it is being stopped", |o| o.contains("Stopping\u{2026}"));
    bench.tell("workflow/connection", json!({ "connected": false }));
    let gone =
        json!({ "error": { "code": -32000, "message": "The server has gone" } });
    bench.answer(&json!({ "workflow/cancel": gone }));
    let outline = bench.lapce.wait_for("both are told", |o| {
        has_node(o, "Alert \"Connection lost\"") && o.contains("The server has gone")
    });
    assert!(!outline.contains("Stopping\u{2026}"), "{outline}");
    assert!(
        has_node(&outline, "Button \"Stop Review of SHOP-12\""),
        "{outline}"
    );

    bench.answer(&json!({}));
    bench.tell("workflow/connection", json!({ "connected": true }));
    bench
        .lapce
        .wait_for("it is back", |o| !has_node(o, "Alert \"Connection lost\""));
    bench.click("Button \"Stop Review of SHOP-12\"");
    bench
        .lapce
        .wait_for("the question", |o| has_node(o, "AlertDialog"));
    bench.lapce.click_node("Label value=\"Stop the Run\"");
    bench
        .lapce
        .wait_for("it ends", |o| !has_node(o, "Group \"Running now\""));
}

pub fn drafts_that_have_changed_are_not_sent() {
    let mut bench = Bench::start();
    bench.start_a_run();
    bench.tell("workflow/changed", json!({ "run": run("done") }));
    bench.lapce.wait_for("the run is done", |o| {
        has_node(o, "Button \"Drafts of Review of SHOP-12\"")
    });
    bench.click("Button \"Drafts of Review of SHOP-12\"");
    let approve = "CheckBox \"Approve Comment on the task\"";
    bench.lapce.wait_for("the drafts", |o| has_node(o, approve));
    bench.click(approve);
    let send = "Label value=\"Send 1 draft to GitLab\u{2026}\"";
    bench
        .lapce
        .wait_for("one can be sent", |o| has_node(o, send));

    let why = "The approved drafts have changed";
    bench.answer(&json!({ "workflow/sendDrafts": refused(why) }));
    bench.click("Button \"Send to GitLab\"");
    bench
        .lapce
        .wait_for("the question", |o| has_node(o, "AlertDialog"));
    bench.lapce.click_node("Label value=\"Cancel\"");
    bench
        .lapce
        .wait_for("no question", |o| !has_node(o, "AlertDialog"));
    no_requests(&bench, "workflow/sendDrafts");
    bench.click("Button \"Send to GitLab\"");
    bench
        .lapce
        .wait_for("the question", |o| has_node(o, "AlertDialog"));
    bench.lapce.click_node("Label value=\"Send 1 draft\"");
    let outline = bench.lapce.wait_for("why not", |o| o.contains(why));
    assert!(!outline.contains("Sent 1 draft"), "{outline}");

    // The editor: what was written is discarded, or the agent's text brought back.
    bench.answer(&json!({}));
    let edit = "Button \"Edit Comment on the task\"";
    bench.click(edit);
    bench.lapce.type_text("Wrong ");
    bench.click("Button \"Discard the changes\"");
    bench.lapce.wait_for("no editor", |o| {
        !has_node(o, "Button \"Save the draft\"") && !o.contains("Wrong")
    });
    let approved = bench.asked("workflow/approveDraft").len();
    assert_eq!(approved, 1, "only the approval was sent");
}

pub fn the_bridge_that_ended_is_started_again() {
    let mut bench = Bench::start();
    bench.answer(&json!({ "workflow/board": "exit" }));
    bench.click("Button \"Sync Board\"");
    bench.lapce.wait_for("why there is nothing", |o| {
        o.contains("The bridge does not run") && has_node(o, "Button \"Try Again\"")
    });
    bench.answer(&json!({}));
    bench.click("Button \"Try Again\"");
    bench
        .lapce
        .wait_for("the tasks", |o| has_node(o, "Group \"Task SHOP-13\""));
}
