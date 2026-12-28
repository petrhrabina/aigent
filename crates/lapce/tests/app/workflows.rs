//! The Workflows panel over the fake bridge, which has a small world of tasks, runs and drafts
//! (`bridge::fake_workflow`). Nothing leaves the computer.

use std::{
    fs::OpenOptions,
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};

use bridge::fake_workflow::{ANSWERS, ASKED, TELL};
use serde_json::{Value, json};

use crate::driver::{Fixture, Lapce, find_node, has_node, subtree, test_bound};

/// The fake bridge, built with the tests.
const FAKE_BRIDGE: &str = env!("CARGO_BIN_EXE_lapce_fake_bridge");

/// Aigent with the panel shown, and the folder the test shares with the fake bridge.
pub struct Bench {
    pub lapce: Lapce,
    pub folder: PathBuf,
}

impl Bench {
    /// The tasks are shown.
    pub fn start() -> Self {
        Self::with_services("agent,docs,workflow")
    }

    pub fn with_services(services: &str) -> Self {
        let mut bench = Self::before_the_tasks(services, &json!({}));
        bench
            .lapce
            .wait_for("the tasks", |o| has_node(o, "Group \"Task SHOP-13\""));
        bench
    }

    /// The panel is shown and has asked for the tasks. `answers` are what the bridge answers.
    pub fn before_the_tasks(services: &str, answers: &Value) -> Self {
        let fixture = Fixture::new();
        let folder = fixture.profile().join("workflow-world");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join(ANSWERS), answers.to_string()).unwrap();
        let fixture = fixture.settings(&settings(&[
            "--services",
            services,
            "--workflow",
            folder.to_str().expect("a path in UTF-8"),
        ]));
        let mut lapce = Lapce::start(fixture);
        lapce.settle();
        lapce.run_command("Toggle Workflows Focus");
        Self { lapce, folder }
    }

    /// What the bridge answers from now on, by the method.
    pub fn answer(&self, answers: &Value) {
        std::fs::write(self.folder.join(ANSWERS), answers.to_string()).unwrap();
    }

    /// Makes the bridge send a notification.
    pub fn tell(&self, method: &str, params: Value) {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.folder.join(TELL))
            .unwrap();
        let message = json!({ "method": method, "params": params });
        writeln!(file, "{message}").unwrap();
    }

    /// The parameters of the requests of `method`.
    pub fn asked(&self, method: &str) -> Vec<Value> {
        let text = std::fs::read_to_string(self.folder.join(ASKED)).unwrap();
        text.lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|asked| asked["method"] == method)
            .map(|asked| asked["params"].clone())
            .collect()
    }

    pub fn wait_until_asked(&mut self, method: &str) {
        let (asked, name) = (self.folder.join(ASKED), format!("\"{method}\""));
        self.lapce.wait_until(method, move || {
            let text = std::fs::read_to_string(&asked).unwrap_or_default();
            text.contains(&name)
        });
    }

    pub fn click(&mut self, node: &str) {
        self.lapce.scroll_into_view(node);
        self.lapce.click_node(node);
        self.lapce.settle();
    }

    /// Starts Review for SHOP-12 through its form and the question.
    pub fn start_a_run(&mut self) {
        self.click("Button \"Runs of SHOP-12\"");
        self.start_a_run_of_an_open_task();
    }

    /// The same when the runs of the task are shown already.
    pub fn start_a_run_of_an_open_task(&mut self) {
        self.click("Button \"Start a workflow for SHOP-12\"");
        self.click("Button \"Model Opus\"");
        self.click("Button \"Effort High\"");
        self.click("Button \"Start the workflow\"");
        self.lapce.wait_for("the question", |o| {
            has_node(o, "AlertDialog \"Start Review for SHOP-12?\"")
        });
        assert_eq!(self.asked("workflow/start"), Vec::<Value>::new());
        self.lapce.click_node("Label value=\"Start the Run\"");
        self.lapce.wait_for("the run", |o| {
            in_group(o, "Running now", "Label value=\"running\"")
        });
    }
}

fn settings(args: &[&str]) -> String {
    let args = serde_json::to_string(args).unwrap();
    format!("[bridge]\ncommand = '{FAKE_BRIDGE}'\nargs = {args}\n")
}

/// Whether `node` is in the group named `group`.
pub fn in_group(outline: &str, group: &str, node: &str) -> bool {
    subtree(outline, &format!("Group \"{group}\"")).is_some_and(|nodes| {
        nodes.iter().any(|line| line.trim_start().starts_with(node))
    })
}

/// The run the fake bridge starts.
pub fn run(state: &str) -> Value {
    json!({
        "id": "run-9", "workflow": "review", "task": "SHOP-12", "state": state,
        "startedAt": "2026-07-01T10:00:00.000Z", "route": "/tasks/SHOP-12/runs/9",
    })
}

pub fn a_run_is_started_followed_and_stopped() {
    let mut bench = Bench::start();
    bench.start_a_run();
    assert_eq!(
        bench.asked("workflow/start"),
        [json!({
            "workflow": "review", "task": "SHOP-12", "model": "opus", "effort": "high",
        })]
    );

    let step = |state: &str| {
        json!({
            "id": "read", "name": "Read the task", "state": state,
            "startedAt": "2026-07-01T10:00:00.000Z",
        })
    };
    bench.tell(
        "workflow/changed",
        json!({ "run": run("running"), "step": step("running") }),
    );
    bench.lapce.wait_for("the step that goes on", |o| {
        in_group(o, "Running now", "ListItem \"Read the task: running\"")
    });
    let mut done = step("done");
    done["finishedAt"] = json!("2026-07-01T10:01:05.000Z");
    done["costUsd"] = json!(0.5);
    bench.tell(
        "workflow/changed",
        json!({ "run": run("running"), "step": done }),
    );
    bench
        .lapce
        .wait_for("the step that has ended with its cost", |o| {
            in_group(o, "Running now", "ListItem \"Read the task: done\"")
                && in_group(o, "Running now", "Label value=\"1m 05s \u{b7} $0.50\"")
        });

    // The time goes on by itself: the timer of the headless app is moved by the test, the time
    // of day is the real one.
    let mut begun = run("running");
    begun["startedAt"] = json!(chrono::Utc::now().to_rfc3339());
    bench.tell("workflow/changed", json!({ "run": begun }));
    let seconds = |outline: &str| {
        let label = |second| format!("Label value=\"{second}s\"");
        (0..60).find(|second| in_group(outline, "Running now", &label(*second)))
    };
    let outline = bench
        .lapce
        .wait_for("the time of the run", |o| seconds(o).is_some());
    let first = seconds(&outline);
    let deadline = Instant::now() + test_bound();
    while seconds(&bench.lapce.snapshot()) == first {
        assert!(
            Instant::now() < deadline,
            "the time stands still at {first:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
        bench.lapce.with_headless(|lapce| {
            lapce.app.advance_clock(Duration::from_secs(1));
        });
    }

    bench.click("Button \"Stop Review of SHOP-12\"");
    bench.lapce.wait_for("the question", |o| {
        has_node(o, "AlertDialog \"Stop Review of SHOP-12?\"")
    });
    assert_eq!(bench.asked("workflow/cancel"), Vec::<Value>::new());
    bench.lapce.click_node("Label value=\"Stop the Run\"");
    bench
        .lapce
        .wait_for("the run ends and stays under its task", |o| {
            !has_node(o, "Group \"Running now\"")
                && in_group(o, "Task SHOP-12", "Label value=\"cancelled\"")
        });
    assert_eq!(bench.asked("workflow/cancel"), [json!({ "run": "run-9" })]);
}

pub fn drafts_are_approved_edited_and_sent_with_their_number() {
    let mut bench = Bench::start();
    bench.start_a_run();
    bench.tell("workflow/changed", json!({ "run": run("done") }));
    bench.lapce.wait_for("the run is done", |o| {
        has_node(o, "Button \"Drafts of Review of SHOP-12\"")
    });
    bench.click("Button \"Drafts of Review of SHOP-12\"");
    let outline = bench.lapce.wait_for("the drafts", |o| {
        in_group(o, "Drafts", "Label value=\"src/Cart.php:12\"")
    });
    assert!(
        has_node(&outline, "Label value=\"No Approved Drafts\""),
        "the approved one is sent already: {outline}"
    );

    bench.click("CheckBox \"Approve Comment on the task\"");
    bench.lapce.wait_for("one can be sent", |o| {
        has_node(o, "Label value=\"Send 1 draft to GitLab\u{2026}\"")
    });
    bench.click("Button \"Edit Comment on the task\"");
    bench.lapce.type_text("Hello. ");
    bench.click("Button \"Save the draft\"");
    bench.lapce.wait_for("the new text", |o| {
        has_node(o, "Label value=\"Hello. The discount is applied twice.\"")
            && !has_node(o, "Button \"Save the draft\"")
    });
    let edited = json!({
        "run": "run-9", "draft": "draft-1", "approved": true,
        "message": "Hello. The discount is applied twice.",
    });
    assert_eq!(bench.asked("workflow/approveDraft").last(), Some(&edited));

    bench.click("Button \"Send to GitLab\"");
    bench.lapce.wait_for("the question says how many", |o| {
        has_node(o, "AlertDialog \"Send 1 draft to GitLab?\"")
    });
    assert_eq!(bench.asked("workflow/sendDrafts"), Vec::<Value>::new());
    bench.lapce.click_node("Label value=\"Send 1 draft\"");
    bench.lapce.wait_for("what was sent", |o| {
        has_node(o, "Label value=\"Sent 1 draft to GitLab.\"")
    });
    assert_eq!(
        bench.asked("workflow/sendDrafts"),
        [json!({ "run": "run-9", "count": 1 })]
    );
}

pub fn a_lost_server_is_told_until_it_is_back() {
    let mut bench = Bench::start();
    bench.tell(
        "workflow/connection",
        json!({ "connected": false, "message": "The Builders server does not run" }),
    );
    let outline = bench.lapce.wait_for("what to do", |o| {
        has_node(o, "Alert \"Connection lost\"")
            && has_node(o, "Label value=\"The Builders server does not run\"")
    });
    assert!(outline.contains("task start"), "{outline}");
    assert!(
        has_node(&outline, "Group \"Task SHOP-13\""),
        "what is known stays: {outline}"
    );

    bench.click("Button \"Runs of SHOP-13\"");
    bench.click("Button \"Prepare SHOP-13\"");
    bench.lapce.wait_for("the failure at the task", |o| {
        in_group(
            o,
            "Task SHOP-13",
            "Label value=\"The server of Builders does not run\"",
        )
    });

    let before = bench.asked("workflow/tasks").len();
    bench.tell("workflow/connection", json!({ "connected": true }));
    bench.lapce.wait_for("the notice goes away", |o| {
        !has_node(o, "Alert \"Connection lost\"")
    });
    let asked = bench.folder.join(ASKED);
    bench.lapce.wait_until("the tasks are read again", move || {
        let text = std::fs::read_to_string(&asked).unwrap();
        text.lines()
            .filter(|line| line.contains("\"workflow/tasks\""))
            .count()
            > before
    });
}

pub fn the_filter_takes_what_is_typed() {
    let mut bench = Bench::start();
    bench.lapce.type_text("total");
    let outline = bench.lapce.wait_for("the tasks that match", |o| {
        !has_node(o, "Group \"Task SHOP-13\"")
    });
    assert!(find_node(&outline, "Group \"Task SHOP-12\"").is_some());
}

pub fn a_task_opens_its_page() {
    let mut bench = Bench::start();
    bench.click("Button \"Open SHOP-12\"");
    // The page of the examples, whatever the route.
    bench.lapce.wait_for("the page in a tab", |o| {
        has_node(o, "Tab \"Storage\"")
            && has_node(o, "Label value=\"/tasks/SHOP-12\"")
            && has_node(o, "Heading \"Ports\"")
    });
}

pub fn a_page_of_a_project_without_pages_is_explained() {
    let mut bench = Bench::with_services("agent,workflow");
    bench.click("Button \"Open SHOP-12\"");
    let outline = bench.lapce.wait_for("why, at the task", |o| {
        in_group(o, "Task SHOP-12", "Label value=\"This project has no pages")
    });
    assert!(!has_node(&outline, "Tab \"/tasks/SHOP-12\""), "{outline}");
}

pub fn a_project_without_workflows_has_no_panel() {
    const SWITCHER: &str = "Button \"Workflows\"";
    let services = settings(&["--services", "agent,docs"]);
    let mut lapce = Lapce::start(Fixture::new().settings(&services));
    lapce.settle();
    lapce.toggle_right_panels();
    lapce.wait_for("it is not known yet", |o| has_node(o, SWITCHER));
    lapce.click_node(SWITCHER);
    lapce.wait_for("the explanation, and no switcher any more", |o| {
        has_node(o, "Label value=\"This project has no workflows\"")
            && !has_node(o, SWITCHER)
    });
}
