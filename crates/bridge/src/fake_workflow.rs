//! The service `workflow` of the fake bridge as a small world: a run that is started is there
//! then, a draft that is approved stays so.
//!
//! The test and the world meet in a folder. What the test appends to the file [`TELL`], a
//! notification on each line, the bridge sends; one about the connection also decides whether
//! requests are answered. Each request of the service is appended to the file [`ASKED`].

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

use serde_json::{Value, json};

/// The notifications to send, written by the test.
pub const TELL: &str = "tell";
/// The requests, written by the bridge.
pub const ASKED: &str = "asked";

/// Writes a message to the standard output.
pub(crate) fn write(mut message: Value) {
    message["jsonrpc"] = json!("2.0");
    let mut out = std::io::stdout().lock();
    writeln!(out, "{message}").expect("write");
    out.flush().expect("flush");
}

struct State {
    connected: bool,
    runs: Vec<Value>,
    /// By the id of the run.
    steps: BTreeMap<String, Vec<Value>>,
    drafts: Vec<Value>,
}

impl State {
    fn put_run(&mut self, run: &Value) {
        match self.runs.iter_mut().find(|known| known["id"] == run["id"]) {
            Some(known) => *known = run.clone(),
            None => self.runs.insert(0, run.clone()),
        }
    }

    fn put_step(&mut self, run: &Value, step: &Value) {
        let id = run["id"].as_str().unwrap_or_default().to_string();
        let steps = self.steps.entry(id).or_default();
        match steps.iter_mut().find(|known| known["id"] == step["id"]) {
            Some(known) => *known = step.clone(),
            None => steps.push(step.clone()),
        }
    }

    fn run(&self, id: &Value) -> Option<Value> {
        self.runs.iter().find(|run| run["id"] == *id).cloned()
    }

    fn take_notification(&mut self, message: &Value) {
        let params = &message["params"];
        match message["method"].as_str() {
            Some("workflow/connection") => {
                self.connected = params["connected"] == true;
            }
            Some("workflow/changed") => {
                self.put_run(&params["run"]);
                if params["step"].is_object() {
                    self.put_step(&params["run"], &params["step"]);
                }
            }
            _ => {}
        }
    }
}

pub(crate) struct World {
    folder: PathBuf,
    state: Arc<Mutex<State>>,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl World {
    /// The world of the examples, without the run that goes on in them.
    pub(crate) fn new(folder: PathBuf, examples: &BTreeMap<String, Value>) -> Self {
        let listed = |name: &str, field: &str| {
            let list = examples[name]["result"][field].as_array();
            list.expect("a list in the example").clone()
        };
        let mut runs = listed("workflow.runs.json", "runs");
        runs.retain(|run| run["state"] != "running");
        let state = Arc::new(Mutex::new(State {
            connected: true,
            runs,
            steps: BTreeMap::new(),
            drafts: listed("workflow.drafts.json", "drafts"),
        }));
        let told = state.clone();
        let tell = folder.join(TELL);
        thread::spawn(move || follow(&tell, &told));
        Self { folder, state }
    }

    /// The result or the error of a request, `None` for what the examples answer.
    pub(crate) fn answer(
        &self,
        method: &str,
        params: &Value,
    ) -> Option<Result<Value, Value>> {
        if !method.starts_with("workflow/") {
            return None;
        }
        let mut asked = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.folder.join(ASKED))
            .expect("the file of the requests");
        let line = json!({ "method": method, "params": params });
        writeln!(asked, "{line}").expect("write the request");

        let mut state = lock(&self.state);
        if !state.connected {
            return Some(Err(json!({
                "code": -32000, "message": "The server of Builders does not run",
            })));
        }
        let missing =
            || Err(json!({ "code": -32001, "message": "There is no such run" }));
        Some(match method {
            "workflow/runs" => {
                let task = &params["task"];
                let is_wanted =
                    |run: &&Value| task.is_null() || run["task"] == *task;
                let runs: Vec<&Value> =
                    state.runs.iter().filter(is_wanted).collect();
                Ok(json!({ "runs": runs }))
            }
            "workflow/run" => match state.run(&params["run"]) {
                Some(run) => {
                    let id = params["run"].as_str().unwrap_or_default();
                    let steps = state.steps.get(id).cloned().unwrap_or_default();
                    Ok(json!({ "run": run, "steps": steps }))
                }
                None => missing(),
            },
            "workflow/start" => {
                let task = params["task"].as_str().unwrap_or_default();
                let run = json!({
                    "id": "run-9",
                    "workflow": params["workflow"],
                    "task": task,
                    "state": "running",
                    "startedAt": "2026-07-01T10:00:00.000Z",
                    "route": format!("/tasks/{task}/runs/9"),
                });
                state.put_run(&run);
                Ok(json!({ "run": run }))
            }
            "workflow/cancel" => match state.run(&params["run"]) {
                Some(mut run) => {
                    run["state"] = json!("cancelled");
                    run["finishedAt"] = json!("2026-07-01T10:01:05.000Z");
                    state.put_run(&run);
                    write(json!({
                        "method": "workflow/changed", "params": { "run": run },
                    }));
                    Ok(json!({}))
                }
                None => missing(),
            },
            "workflow/drafts" => Ok(json!({ "drafts": state.drafts })),
            "workflow/approveDraft" => {
                let draft = state
                    .drafts
                    .iter_mut()
                    .find(|draft| draft["id"] == params["draft"]);
                match draft {
                    Some(draft) => {
                        draft["approved"] = params["approved"].clone();
                        if params["message"].is_string() {
                            draft["message"] = params["message"].clone();
                        }
                        Ok(json!({ "draft": draft }))
                    }
                    None => missing(),
                }
            }
            "workflow/sendDrafts" => {
                let ready: Vec<&mut Value> = state
                    .drafts
                    .iter_mut()
                    .filter(|draft| {
                        draft["approved"] == true && draft["sentAt"].is_null()
                    })
                    .collect();
                let sent = ready.len();
                if params["count"] == json!(sent) {
                    for draft in ready {
                        draft["sentAt"] = json!("2026-07-01T10:05:00.000Z");
                    }
                    Ok(json!({ "sent": sent }))
                } else {
                    Err(json!({
                        "code": -32002, "message": "The approved drafts have changed",
                    }))
                }
            }
            _ => return None,
        })
    }
}

/// Sends what is appended to the file `tell`, for as long as the process runs.
fn follow(tell: &Path, state: &Mutex<State>) {
    let mut sent = 0;
    loop {
        // There is no file until the test has something to tell.
        let text = fs::read_to_string(tell).unwrap_or_default();
        // A line without its end is still being written.
        while let Some(length) = text[sent..].find('\n') {
            let line = &text[sent..sent + length];
            sent += length + 1;
            let message: Value = serde_json::from_str(line).expect("a notification");
            let mut state = lock(state);
            state.take_notification(&message);
            write(message);
        }
        thread::sleep(Duration::from_millis(10));
    }
}
