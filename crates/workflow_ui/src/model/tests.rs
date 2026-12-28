//! The model over a host whose bridge answers when the test says so.

use std::{cell::RefCell, rc::Rc};

use bridge::{
    RpcError,
    workflow::{Changed, Connection, PreparationState, RunState, TaskView},
};
use chrono::{DateTime, Utc};
use floem::reactive::{Scope, SignalGet, SignalWith};
use serde_json::{Value, json};

use super::{Loaded, Outcome, Place, Service, Shown, Workflows};
use crate::{
    format::parse_time,
    host::{Answer, Host, Introduced},
};

/// A request that waits for its answer.
struct Asked {
    method: &'static str,
    params: Value,
    done: Answer,
}

#[derive(Default)]
struct FakeHost {
    asked: RefCell<Vec<Asked>>,
}

impl Host for FakeHost {
    fn is_set_up(&self) -> bool {
        true
    }

    fn introduce(&self, done: Introduced) {
        done(Ok(vec!["workflow".to_string()]));
    }

    fn request(&self, method: &'static str, params: Value, done: Answer) {
        self.asked.borrow_mut().push(Asked {
            method,
            params,
            done,
        });
    }

    fn open_page(&self, route: &str) -> Result<(), String> {
        Err(format!("no {route}"))
    }
}

struct Bench {
    host: Rc<FakeHost>,
    workflows: Workflows,
}

const NOW: &str = "2026-07-01T10:00:00.000Z";

fn now() -> DateTime<Utc> {
    parse_time(NOW).unwrap()
}

impl Bench {
    /// The panel is open and nothing it asked for has been answered.
    fn open() -> Self {
        let host = Rc::new(FakeHost::default());
        let workflows =
            Workflows::with_clock(Scope::new(), host.clone(), Rc::new(now));
        workflows.open();
        Self { host, workflows }
    }

    /// The panel shows two tasks and one run that has ended.
    fn ready() -> Self {
        let bench = Self::open();
        bench.answer(
            "workflow/list",
            json!({ "workflows": [
                { "id": "context", "name": "Context", "needsPreparation": false },
                { "id": "review", "name": "Review", "needsPreparation": true },
            ]}),
        );
        bench.answer("workflow/tasks", tasks(&["A-1", "A-2"]));
        bench.answer(
            "workflow/runs",
            json!({ "runs": [run("r1", "A-1", "done")], "nextCursor": "30" }),
        );
        bench
    }

    /// Takes the oldest request of `method` that waits.
    #[track_caller]
    fn take(&self, method: &str) -> Asked {
        let mut asked = self.host.asked.borrow_mut();
        let methods: Vec<_> = asked.iter().map(|asked| asked.method).collect();
        let at = methods
            .iter()
            .position(|known| *known == method)
            .unwrap_or_else(|| panic!("no {method} waits, only {methods:?}"));
        asked.remove(at)
    }

    /// Answers the oldest request of `method` and returns its parameters.
    #[track_caller]
    fn answer(&self, method: &str, result: Value) -> Value {
        let asked = self.take(method);
        (asked.done)(Ok(result));
        asked.params
    }

    #[track_caller]
    fn refuse(&self, method: &str, code: i64, message: &str) {
        (self.take(method).done)(Err(RpcError::new(code, message)));
    }

    fn waits(&self, method: &str) -> usize {
        let asked = self.host.asked.borrow();
        asked.iter().filter(|asked| asked.method == method).count()
    }

    fn tell(&self, run: Value, step: Option<Value>) {
        let mut params = json!({ "run": run });
        if let Some(step) = step {
            params["step"] = step;
        }
        let changed: Changed = serde_json::from_value(params).unwrap();
        self.workflows.run_changed(changed);
    }

    fn state(&self, run: &str) -> Option<RunState> {
        self.workflows.run(run).map(|run| run.state)
    }

    fn outcome(&self, place: Place) -> Option<Outcome> {
        self.workflows.outcome(&place)
    }
}

fn task(key: &str) -> Value {
    json!({
        "key": key, "title": "A task", "state": "New", "route": format!("/tasks/{key}"),
        "preparation": { "state": "none" },
    })
}

fn tasks(keys: &[&str]) -> Value {
    json!({ "tasks": keys.iter().map(|key| task(key)).collect::<Vec<_>>() })
}

fn run(id: &str, task: &str, state: &str) -> Value {
    json!({
        "id": id, "workflow": "review", "task": task, "state": state,
        "startedAt": format!("2026-07-01T09:0{}:00.000Z", &id[1..]),
        "route": format!("/tasks/{task}/runs/{id}"),
    })
}

fn ids(runs: &im::Vector<String>) -> Vec<&str> {
    runs.iter().map(String::as_str).collect()
}

fn step(id: &str, state: &str) -> Value {
    json!({ "id": id, "name": id, "state": state })
}

fn draft(id: &str, message: &str, approved: bool) -> Value {
    json!({ "id": id, "title": id, "message": message, "approved": approved })
}

#[test]
fn a_run_that_goes_on_has_its_steps_followed_to_the_end() {
    let bench = Bench::ready();
    bench.tell(run("r2", "A-1", "running"), None);
    assert_eq!(ids(&bench.workflows.run_list(&None).runs), ["r2", "r1"]);
    let detail = json!({
        "run": run("r2", "A-1", "running"), "steps": [step("read", "running")],
    });
    assert_eq!(bench.answer("workflow/run", detail), json!({ "run": "r2" }));

    bench.tell(run("r2", "A-1", "running"), Some(step("read", "done")));
    bench.tell(run("r2", "A-1", "running"), Some(step("write", "running")));
    let states = || {
        bench.workflows.steps.with(|steps| {
            let steps = steps.get("r2").and_then(Loaded::ready).unwrap();
            steps.iter().map(|step| step.state).collect::<Vec<_>>()
        })
    };
    assert_eq!(states(), [RunState::Done, RunState::Running]);
    assert_eq!(bench.waits("workflow/run"), 0, "the steps are told");

    bench.tell(run("r2", "A-1", "failed"), None);
    assert_eq!(bench.state("r2"), Some(RunState::Failed));
    assert_eq!(bench.waits("workflow/run"), 1, "the last word on the steps");
}

#[test]
fn an_answer_from_before_the_end_of_a_run_does_not_bring_it_back() {
    let bench = Bench::ready();
    bench.workflows.toggle_task("A-1");
    bench.tell(run("r2", "A-1", "running"), None);
    bench.tell(run("r2", "A-1", "cancelled"), None);
    let late = json!({ "runs": [run("r2", "A-1", "running")] });
    bench.answer("workflow/runs", late);
    assert_eq!(bench.state("r2"), Some(RunState::Cancelled));
    let list = bench.workflows.run_list(&Some("A-1".to_string()));
    assert_eq!(ids(&list.runs), ["r2"]);
}

#[test]
fn the_history_is_read_by_pages_without_a_run_twice() {
    let bench = Bench::ready();
    // It moves the runs of the next page by one.
    bench.tell(run("r3", "A-2", "done"), None);
    bench.workflows.load_older_runs(None);
    let page =
        json!({ "runs": [run("r1", "A-1", "done"), run("r0", "A-1", "done")] });
    let params = bench.answer("workflow/runs", page);
    assert_eq!(params, json!({ "limit": 30, "cursor": "30" }));
    let list = bench.workflows.run_list(&None);
    assert_eq!(ids(&list.runs), ["r3", "r1", "r0"]);
    assert_eq!(list.next, None);
}

#[test]
fn a_run_is_started_and_shown_under_its_task() {
    let bench = Bench::ready();
    bench.workflows.toggle_form("A-1");
    let form = bench.workflows.form.get().unwrap();
    assert_eq!(
        form.workflow.as_deref(),
        Some("context"),
        "needs no preparation"
    );
    let form = super::StartForm {
        effort: Some("high"),
        ..form
    };
    bench.workflows.start(&form);
    let params = bench.answer(
        "workflow/start",
        json!({ "run": run("r2", "A-1", "running") }),
    );
    assert_eq!(
        params,
        json!({ "workflow": "context", "task": "A-1", "effort": "high" })
    );
    assert_eq!(bench.workflows.form.get(), None);
    assert!(bench.workflows.open_tasks.get().contains("A-1"));
    assert!(bench.workflows.is_anything_running());
}

#[test]
fn a_start_that_is_not_allowed_now_says_what_to_do() {
    let bench = Bench::ready();
    bench.workflows.toggle_form("A-1");
    bench.workflows.start(&bench.workflows.form.get().unwrap());
    bench.refuse("workflow/start", -32002, "Another run goes on.");
    let Some(Outcome::Failed(message)) = bench.outcome(Place::Start("A-1".into()))
    else {
        panic!("the failure is shown at the form");
    };
    assert!(
        message.contains("Another run goes on. One run goes"),
        "{message}"
    );
    assert!(bench.workflows.form.get().is_some(), "the choice stays");
}

#[test]
fn a_run_is_stopped_once() {
    let bench = Bench::ready();
    bench.workflows.cancel("r1");
    bench.workflows.cancel("r1");
    assert_eq!(bench.waits("workflow/cancel"), 1);
    bench.refuse("workflow/cancel", -32002, "It has ended.");
    let failed = Outcome::Failed("It has ended.".to_string());
    assert_eq!(bench.outcome(Place::Run("r1".into())), Some(failed));
    assert_eq!(bench.waits("workflow/run"), 1, "how it ended is read");
}

#[test]
fn a_failed_preparation_is_told_once() {
    let bench = Bench::ready();
    let place = || Place::Task("A-1".to_string());
    bench.workflows.prepare("A-1");
    assert!(bench.outcome(place()).unwrap().is_busy());
    let mut changed = task("A-1");
    changed["preparation"] = json!({ "state": "failed", "error": "No branch" });
    let changed = serde_json::from_value(json!({ "task": changed })).unwrap();
    bench.workflows.task_changed(changed);
    bench.refuse("workflow/prepare", -32000, "No branch");
    assert_eq!(bench.outcome(place()), None, "the task says it");
    let state = bench.workflows.task("A-1").unwrap().preparation.state;
    assert_eq!(state, PreparationState::Failed);
}

#[test]
fn only_the_tasks_of_the_view_that_is_shown_are_taken() {
    let bench = Bench::ready();
    bench.workflows.show(Shown::Tasks(TaskView::Backlog));
    bench.workflows.show(Shown::Tasks(TaskView::Archive));
    bench.answer("workflow/tasks", tasks(&["B-1"]));
    assert_eq!(bench.workflows.tasks.get(), Loaded::Loading);
    let params = bench.answer("workflow/tasks", tasks(&["C-1"]));
    assert_eq!(params, json!({ "view": "archive" }));
    assert!(bench.workflows.task("C-1").is_some());
}

#[test]
fn a_connection_that_is_back_reads_everything_anew() {
    let bench = Bench::ready();
    let connection = |connected, message: Option<&str>| Connection {
        connected,
        message: message.map(str::to_string),
    };
    bench
        .workflows
        .connection_changed(&connection(false, Some("Run it")));
    assert_eq!(bench.workflows.lost.get().as_deref(), Some("Run it"));
    assert!(bench.workflows.task("A-1").is_some(), "what is known stays");
    assert_eq!(bench.waits("workflow/tasks"), 0);

    bench.workflows.connection_changed(&connection(true, None));
    assert_eq!(bench.workflows.lost.get(), None);
    for method in ["workflow/list", "workflow/tasks", "workflow/runs"] {
        assert_eq!(bench.waits(method), 1, "{method}");
    }
}

#[test]
fn a_bridge_that_has_ended_can_be_started_again() {
    let bench = Bench::ready();
    bench.workflows.bridge_ended("It crashed");
    let failed = Service::Failed("It crashed".to_string());
    assert_eq!(bench.workflows.service.get(), failed);
    bench.workflows.open();
    assert_eq!(
        bench.workflows.service.get(),
        failed,
        "only the user retries"
    );
    bench.workflows.retry();
    assert_eq!(bench.workflows.service.get(), Service::Ready);
    assert_eq!(bench.waits("workflow/tasks"), 1);
}

#[test]
fn drafts_are_approved_edited_and_sent_with_their_number() {
    let bench = Bench::ready();
    let workflows = &bench.workflows;
    workflows.toggle_drafts("r1");
    let sent = json!({
        "id": "d3", "title": "d3", "message": "", "approved": true,
        "sentAt": "2026-07-01T09:30:00.000Z",
    });
    let drafts = [draft("d1", "One", false), draft("d2", "Two", true), sent];
    bench.answer("workflow/drafts", json!({ "drafts": drafts }));
    assert_eq!(workflows.drafts_to_send("r1"), 1, "one is sent already");

    workflows.approve("r1", "d1", true);
    let params = bench.answer(
        "workflow/approveDraft",
        json!({ "draft": draft("d1", "One", true) }),
    );
    assert_eq!(
        params,
        json!({ "run": "r1", "draft": "d1", "approved": true })
    );
    assert_eq!(workflows.drafts_to_send("r1"), 2);

    let edited = ("r1".to_string(), "d1".to_string());
    floem::reactive::SignalUpdate::set(&workflows.editing, Some(edited));
    workflows.send_drafts("r1", 2);
    assert_eq!(bench.waits("workflow/sendDrafts"), 0, "a text is not saved");
    workflows.save_draft("r1", "d1", "Better".to_string());
    let params = bench.answer(
        "workflow/approveDraft",
        json!({ "draft": draft("d1", "Better", true) }),
    );
    assert_eq!(params["message"], "Better");
    assert_eq!(params["approved"], true, "the approval stays");
    assert_eq!(workflows.editing.get(), None);

    workflows.send_drafts("r1", 2);
    let params = bench.answer("workflow/sendDrafts", json!({ "sent": 2 }));
    assert_eq!(params, json!({ "run": "r1", "count": 2 }));
    let done = Outcome::Done("Sent 2 drafts to GitLab.".to_string());
    assert_eq!(bench.outcome(Place::Drafts("r1".into())), Some(done));
    assert_eq!(bench.waits("workflow/drafts"), 1);
}

#[test]
fn a_page_that_cannot_be_opened_is_told_where_it_was_clicked() {
    let bench = Bench::ready();
    let place = Place::Task("A-1".to_string());
    bench.workflows.open_page("/tasks/A-1", &place);
    let failed = Outcome::Failed("no /tasks/A-1".to_string());
    assert_eq!(bench.outcome(place), Some(failed));
}
