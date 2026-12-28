//! Threads of the fake bridge that can be talked to. They are kept in a file, so a bridge that is
//! started again goes on with them, as the real one does.
//!
//! A prompt is a script: each of its words that starts with `+` makes something happen, in their
//! order. One without such a word is answered with `You said: ` and its text.
//!
//! | Word | What happens |
//! | --- | --- |
//! | `+chunks:N` | an answer in N pieces: `chunk 0chunk 1…` |
//! | `+thought` | a thought |
//! | `+tool` | a tool call that is completed |
//! | `+tool_fail` | one that fails |
//! | `+read:NAME` | a file that is read |
//! | `+edit:FILE` | puts another first line into the file in the folder of the thread |
//! | `+write:FILE` | writes [`WRITTEN_TEXT`] to the file in the folder of the thread |
//! | `+todo` | a plan of three entries |
//! | `+permission` | asks whether a command may run, and says `answer: ` and the option |
//! | `+permission:subagent` | the same of a tool call in a subagent |
//! | `+plan` | asks for the approval of a plan, and says `answer: ` and the option |
//! | `+question` | asks two questions, and says `answer: ` and the answers |
//! | `+withdraw` | asks whether a command may run and takes it back |
//! | `+subagent` | a tool call with a subagent that says something and calls a tool |
//! | `+background` | a background task, which goes on after the turn |
//! | `+background:tool` | the same, started by a tool call that is completed |
//! | `+usage:N` | N percent of the context are used |
//! | `+pairs:N` | N short messages of both, as if they had been sent before |
//! | `+hold` | works until the turn is cancelled |
//! | `+until:FILE` | works until the file is in the folder of the thread, or it is cancelled |
//! | `+fail` | the turn fails and the thread with it |
//! | `+exit:CODE` | the whole bridge exits |
//! | `+exit_when:FILE` | goes on, and the whole bridge exits once the file is there |
//! | `+exit_on:METHOD` | the whole bridge exits at the next request of `agent/METHOD` |
//! | `+refuse:METHOD` | the next request of `agent/METHOD` is refused |
//! | `+renew` | the next `agent/rewind` makes a new thread of this one |
//! | `+output:N` | a command that has written N lines, the last of them red |
//! | `+rewrite:FILE` | puts [`REWRITTEN`] other lines in place of the text of the file |
//! | `+cost:N` | the thread has cost N cents |

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Sender},
    },
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::output::write;

/// How often a turn that waits looks whether it may go on.
const LOOK: Duration = Duration::from_millis(10);

/// What `+write` writes.
pub const WRITTEN_TEXT: &str = "written by the agent\n";

/// How many lines `+rewrite` writes.
pub const REWRITTEN: usize = 300;

/// What is in the file.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Stored {
    /// The oldest first.
    pub threads: Vec<StoredThread>,
    /// The methods, without `agent/`, whose next request the whole bridge exits at.
    #[serde(default)]
    pub exit_on: Vec<String>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct StoredThread {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub archived: bool,
    /// The account it was started with; `None` is the default one.
    #[serde(default)]
    pub profile: Option<String>,
    /// How often its agent was started.
    pub starts: u32,
    /// The updates, each as the parameters of `agent/update`.
    pub history: Vec<Value>,
}

impl Stored {
    /// What a fake bridge left in the file at `path`.
    pub fn read(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).expect("the threads"),
            Err(_) => Self::default(),
        }
    }

    /// Adds a thread of the project at `cwd` with a message and its answer.
    pub fn thread(mut self, cwd: &Path, id: &str, title: &str) -> Self {
        self.threads.push(StoredThread {
            id: id.to_string(),
            title: title.to_string(),
            cwd: cwd.display().to_string(),
            history: vec![
                json!({"thread": id, "update": {
                    "sessionUpdate": "user_message_chunk",
                    "content": {"type": "text", "text": title},
                    "_meta": {"messageId": format!("{id}-before")},
                }}),
                json!({"thread": id, "update": text(&format!("You said: {title}"))}),
            ],
            ..StoredThread::default()
        });
        self
    }

    /// Writes them for a fake bridge that is given `path`.
    pub fn write(&self, path: &Path) {
        let text = serde_json::to_string(self).expect("threads");
        std::fs::write(path, text).expect("write the threads");
    }
}

/// What a thread does now.
#[derive(Default)]
struct Live {
    /// Its agent runs.
    started: bool,
    /// The turn that runs is to stop when this is set.
    turn: Option<Arc<AtomicBool>>,
    mode: String,
    model: String,
    effort: String,
}

#[derive(Default)]
struct State {
    stored: Stored,
    live: HashMap<String, Live>,
    waiting: HashMap<String, Sender<Value>>,
    /// The methods whose next request is refused.
    refused: Vec<String>,
    /// The next rewind makes a new thread.
    renews: bool,
}

/// The service `agent`.
pub struct Agent {
    file: Option<PathBuf>,
    state: Mutex<State>,
    last_id: AtomicU64,
}

type Answer = Result<Value, (i64, String)>;

impl Agent {
    /// The threads of `file`; an empty path keeps them nowhere.
    pub(super) fn new(file: &Path) -> Arc<Self> {
        let file = (!file.as_os_str().is_empty()).then(|| file.to_path_buf());
        let stored = file.as_deref().map(Stored::read).unwrap_or_default();
        // Above every id the bridge before gave: each update used at most two.
        let updates = stored.threads.iter().map(|thread| thread.history.len());
        let used = stored.threads.len() + 2 * updates.sum::<usize>();
        Arc::new(Self {
            last_id: AtomicU64::new(used as u64),
            state: Mutex::new(State {
                stored,
                ..State::default()
            }),
            file,
        })
    }

    /// Whether `message` is for this service, which has then taken it.
    pub(super) fn take(self: &Arc<Self>, message: &Value) -> bool {
        let id = &message["id"];
        let Some(method) = message["method"].as_str() else {
            let waiting = id.as_str().and_then(|id| self.lock().waiting.remove(id));
            if let Some(waiting) = waiting {
                // The turn may have been cancelled meanwhile.
                let _ = waiting.send(message["result"].clone());
            }
            return true;
        };
        let Some(method) = method.strip_prefix("agent/") else {
            return false;
        };
        let params = &message["params"];
        self.exit_on(method);
        if take_out(&mut self.lock().refused, method) {
            let why = format!("Claude refuses {method}");
            respond(id, Err((-32002, why)));
            return true;
        }
        if method == "prompt" {
            self.prompt(id.clone(), params.clone());
            return true;
        }
        let answer = match method {
            "threads" => Ok(self.threads(params)),
            "new" => self.create(params),
            "load" => self.load(params),
            "cancel" => self.on_live(params, |live| {
                if let Some(turn) = &live.turn {
                    turn.store(true, Ordering::Release);
                }
                json!({})
            }),
            "configure" => self.configure(params),
            "close" => {
                self.close(params);
                Ok(json!({}))
            }
            "rename" => self.on_stored(params, |thread| {
                thread.title =
                    params["title"].as_str().unwrap_or_default().to_string();
            }),
            "archive" => {
                self.close(params);
                self.on_stored(params, |thread| thread.archived = true)
            }
            "rewind" => self.rewind(params),
            "stopTask" => self.stop_task(params),
            "profiles" => Ok(json!({
                "profiles": [
                    {"id": "claude", "name": "Claude"},
                    {"id": "work", "name": "Claude Work"},
                    {"id": "key", "name": "API Key"},
                ],
                "default": "claude",
            })),
            // The second account is limited by what it spends.
            "usage" if params["profile"] == "work" => Ok(json!({"windows": [
                {"kind": "monthly_cap", "usedPercent": 50, "used": 1246.86,
                 "limit": 2500, "currency": "USD", "resetsAt": "2126-01-01T00:00:00.000Z"},
            ]})),
            // The third one pays for what it uses.
            "usage" if params["profile"] == "key" => Ok(json!({"windows": []})),
            "usage" => Ok(json!({"windows": [
                {"kind": "five_hour", "usedPercent": 12, "resetsAt": NOW},
                {"kind": "seven_day", "usedPercent": 64, "resetsAt": NOW},
            ]})),
            other => Err((-32601, format!("Method not found: agent/{other}"))),
        };
        respond(id, answer);
        true
    }

    /// Exits when that was asked for at `method`. The next bridge does not.
    fn exit_on(&self, method: &str) {
        let mut state = self.lock();
        if take_out(&mut state.stored.exit_on, method) {
            self.save(&state);
            std::process::exit(3);
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("no turn panicked")
    }

    fn save(&self, state: &State) {
        if let Some(file) = &self.file {
            state.stored.write(file);
        }
    }

    fn threads(&self, params: &Value) -> Value {
        let mut state = self.lock();
        // One that was started elsewhere since is in the file only.
        for thread in self
            .file
            .as_deref()
            .map(Stored::read)
            .unwrap_or_default()
            .threads
        {
            if find(&mut state, &thread.id).is_none() {
                state.stored.threads.push(thread);
            }
        }
        let state = &*state;
        let threads: Vec<Value> = state
            .stored
            .threads
            .iter()
            .rev()
            .filter(|thread| !thread.archived && params["cwd"] == *thread.cwd)
            .map(|thread| {
                let working = state
                    .live
                    .get(&thread.id)
                    .is_some_and(|live| live.turn.is_some());
                json!({
                    "id": thread.id,
                    "title": thread.title,
                    "cwd": thread.cwd,
                    "updatedAt": NOW,
                    "status": if working { "working" } else { "idle" },
                    "profile": thread.profile.as_deref().unwrap_or("claude"),
                })
            })
            .collect();
        let start: usize = params["cursor"]
            .as_str()
            .and_then(|cursor| cursor.parse().ok())
            .unwrap_or(0);
        let limit = params["limit"].as_u64().unwrap_or(100) as usize;
        let end = (start + limit).min(threads.len());
        let mut page = json!({"threads": threads[start.min(end)..end]});
        if end < threads.len() {
            page["nextCursor"] = json!(end.to_string());
        }
        page
    }

    fn create(&self, params: &Value) -> Answer {
        let id = format!("thread-{}", self.next_id());
        let mut state = self.lock();
        state.stored.threads.push(StoredThread {
            id: id.clone(),
            cwd: params["cwd"].as_str().unwrap_or_default().to_string(),
            profile: params["profile"].as_str().map(str::to_string),
            // Not listed until something is said in it.
            archived: true,
            ..StoredThread::default()
        });
        let live = state.live.entry(id.clone()).or_default();
        configure(live, params);
        let options = self.start(&mut state, &id);
        self.save(&state);
        Ok(json!({"thread": id, "options": options}))
    }

    fn load(&self, params: &Value) -> Answer {
        let id = params["thread"].as_str().unwrap_or_default();
        let mut state = self.lock();
        let Some(thread) = find(&mut state, id) else {
            return Err(missing());
        };
        for update in &thread.history {
            write(json!({"method": "agent/update", "params": update}));
        }
        let mut opened = json!({"thread": id});
        let live = state.live.entry(id.to_string()).or_default();
        if live.started || params["start"] != false {
            opened["options"] = self.start(&mut state, id);
        }
        self.save(&state);
        Ok(opened)
    }

    /// Starts the agent of the thread, if it does not run, and returns its options.
    fn start(&self, state: &mut State, id: &str) -> Value {
        let live = state.live.entry(id.to_string()).or_default();
        let started = std::mem::replace(&mut live.started, true);
        let options = options(live);
        if !started && let Some(thread) = find(state, id) {
            thread.starts += 1;
        }
        options
    }

    fn configure(&self, params: &Value) -> Answer {
        let id = params["thread"].as_str().unwrap_or_default();
        let mut state = self.lock();
        let Some(live) = state.live.get_mut(id) else {
            return Err(missing());
        };
        configure(live, params);
        let options = self.start(&mut state, id);
        Ok(json!({"options": options}))
    }

    fn on_live(
        &self,
        params: &Value,
        act: impl FnOnce(&mut Live) -> Value,
    ) -> Answer {
        let id = params["thread"].as_str().unwrap_or_default();
        self.lock().live.get_mut(id).map(act).ok_or_else(missing)
    }

    fn on_stored(
        &self,
        params: &Value,
        act: impl FnOnce(&mut StoredThread),
    ) -> Answer {
        let id = params["thread"].as_str().unwrap_or_default();
        let mut state = self.lock();
        act(find(&mut state, id).ok_or_else(missing)?);
        self.save(&state);
        Ok(json!({}))
    }

    fn close(&self, params: &Value) {
        let id = params["thread"].as_str().unwrap_or_default();
        let live = self.lock().live.remove(id);
        if let Some(turn) = live.and_then(|live| live.turn) {
            turn.store(true, Ordering::Release);
        }
    }

    fn rewind(&self, params: &Value) -> Answer {
        let message = &params["message"];
        let id = params["thread"].clone();
        let mut found = false;
        let done = self.on_stored(params, |thread| {
            let at = thread.history.iter().position(|update| {
                update["update"]["_meta"]["messageId"] == *message
            });
            if let Some(at) = at {
                thread.history.truncate(at);
                found = true;
            }
        });
        done?;
        if !found {
            return Err((-32002, "This message cannot be edited".to_string()));
        }
        let mut state = self.lock();
        if !std::mem::take(&mut state.renews) {
            return Ok(json!({"thread": id}));
        }
        let id = id.as_str().unwrap_or_default();
        let new = format!("thread-{}", self.next_id());
        let mut thread = find(&mut state, id).ok_or_else(missing)?.clone();
        thread.id = new.clone();
        for update in &mut thread.history {
            update["thread"] = json!(new);
        }
        if let Some(old) = find(&mut state, id) {
            old.archived = true;
        }
        state.stored.threads.push(thread);
        let live = state.live.remove(id).unwrap_or_default();
        state.live.insert(new.clone(), live);
        self.save(&state);
        Ok(json!({"thread": new}))
    }

    fn stop_task(&self, params: &Value) -> Answer {
        let id = params["thread"].as_str().unwrap_or_default();
        self.tell(
            id,
            json!({
                "sessionUpdate": "tool_call_update", "status": "failed",
                "toolCallId": params["task"],
            }),
            None,
        );
        Ok(json!({}))
    }

    fn next_id(&self) -> u64 {
        self.last_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn prompt(self: &Arc<Self>, request: Value, params: Value) {
        let id = params["thread"].as_str().unwrap_or_default().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut state = self.lock();
            let Some(live) = state.live.get_mut(&id) else {
                return respond(&request, Err(missing()));
            };
            if live.turn.is_some() {
                let busy = "Claude still works on the previous message";
                return respond(&request, Err((-32002, busy.to_string())));
            }
            live.turn = Some(stop.clone());
        }
        let agent = self.clone();
        thread::spawn(move || {
            let turn = Turn {
                agent: &agent,
                thread: &id,
                stop: &stop,
            };
            let answer = turn.run(&params);
            let cancelled = stop.load(Ordering::Acquire);
            if let Some(live) = agent.lock().live.get_mut(&id) {
                live.turn = None;
            }
            agent.status(&id, if answer.is_err() { "failed" } else { "idle" });
            let reason = if cancelled { "cancelled" } else { "end_turn" };
            respond(&request, answer.map(|()| json!({"stopReason": reason})));
        });
    }

    fn status(&self, id: &str, status: &str) {
        let mut state = self.lock();
        let Some(thread) = find(&mut state, id) else {
            return;
        };
        write(json!({"method": "agent/status", "params": {
            "thread": id, "cwd": thread.cwd, "status": status,
            "title": thread.title, "updatedAt": NOW,
        }}));
    }

    /// Sends an update and keeps it for the history.
    fn tell(&self, id: &str, update: Value, parent: Option<&str>) {
        let mut params = json!({"thread": id, "update": update});
        if let Some(parent) = parent {
            params["parent"] = json!(parent);
        }
        let mut state = self.lock();
        write(json!({"method": "agent/update", "params": params}));
        if params["update"]["sessionUpdate"] != "usage_update"
            && let Some(thread) = find(&mut state, id)
        {
            thread.history.push(params);
            self.save(&state);
        }
    }
}

/// The time of everything.
const NOW: &str = "2026-07-01T09:30:00.000Z";

fn find<'a>(state: &'a mut State, id: &str) -> Option<&'a mut StoredThread> {
    let mut threads = state.stored.threads.iter_mut();
    threads.find(|thread| thread.id == id)
}

/// Takes `what` out of `list`. Returns whether it was there.
fn take_out(list: &mut Vec<String>, what: &str) -> bool {
    let at = list.iter().position(|of| of == what);
    at.map(|at| list.remove(at)).is_some()
}

fn missing() -> (i64, String) {
    (-32001, "This thread is not open".to_string())
}

fn respond(id: &Value, answer: Answer) {
    write(match answer {
        Ok(result) => json!({"id": id, "result": result}),
        Err((code, message)) => json!({
            "id": id, "error": {"code": code, "message": message},
        }),
    });
}

fn configure(live: &mut Live, params: &Value) {
    let given = |name: &str| params[name].as_str().map(str::to_string);
    if let Some(model) = given("model") {
        live.model = model;
    }
    if let Some(effort) = given("effort") {
        live.effort = effort;
    }
    if let Some(mode) = given("mode") {
        live.mode = mode;
    }
}

fn options(live: &Live) -> Value {
    let or = |given: &str, default: &str| {
        let given = if given.is_empty() { default } else { given };
        given.to_string()
    };
    // The small model has no efforts, as a real one.
    let has_efforts = live.model != "haiku";
    let efforts = match has_efforts {
        true => json!([
            {"id": "low", "name": "Low"},
            {"id": "medium", "name": "Medium"},
            {"id": "high", "name": "High", "description": "Thinks longer"},
        ]),
        false => json!([]),
    };
    let mut options = json!({
        "models": [
            {"id": "opus", "name": "Opus", "description": "The most capable model"},
            {"id": "haiku", "name": "Haiku"},
        ],
        "model": or(&live.model, "opus"),
        "efforts": efforts,
        "modes": [
            {"id": "default", "name": "Ask", "description": "Asks before edits and commands"},
            {"id": "acceptEdits", "name": "Accept edits"},
            {"id": "plan", "name": "Plan"},
            {"id": "auto", "name": "Auto"},
        ],
        "mode": or(&live.mode, "default"),
        "commands": [
            {"name": "compact", "description": "Shorten the conversation", "argumentHint": "[instructions]"},
            {"name": "context", "description": "Show what fills the context"},
        ],
    });
    if has_efforts {
        options["effort"] = json!(or(&live.effort, "medium"));
    }
    options
}

fn text(text: &str) -> Value {
    chunk("agent_message_chunk", text)
}

fn chunk(kind: &str, text: &str) -> Value {
    json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}})
}

/// A turn that runs, on a thread of its own.
struct Turn<'a> {
    agent: &'a Agent,
    thread: &'a str,
    stop: &'a AtomicBool,
}

impl Turn<'_> {
    fn run(&self, params: &Value) -> Result<(), (i64, String)> {
        let blocks = params["content"].as_array().cloned().unwrap_or_default();
        let said = blocks
            .iter()
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if let Some(thread) = find(&mut self.agent.lock(), self.thread) {
            thread.archived = false;
            if thread.title.is_empty() {
                thread.title = said.lines().next().unwrap_or("").to_string();
            }
        }
        self.agent.status(self.thread, "working");
        let message = format!("message-{}", self.agent.next_id());
        for block in blocks {
            self.tell(json!({
                "sessionUpdate": "user_message_chunk", "content": block,
                "_meta": {"messageId": message},
            }));
        }
        let started = {
            let mut state = self.agent.lock();
            let live = state.live.get(self.thread);
            let new = live.is_some_and(|live| !live.started);
            let options = self.agent.start(&mut state, self.thread);
            self.agent.save(&state);
            new.then_some(options)
        };
        if let Some(options) = started {
            write(json!({"method": "agent/options", "params": {
                "thread": self.thread, "options": options,
            }}));
        }
        let words: Vec<_> = said
            .split_whitespace()
            .filter_map(|word| word.strip_prefix('+'))
            .collect();
        if words.is_empty() {
            self.tell(text(&format!("You said: {said}")));
        }
        for word in words {
            let (name, value) = word.split_once(':').unwrap_or((word, ""));
            self.act(name, value)?;
            if self.stop.load(Ordering::Acquire) {
                break;
            }
        }
        Ok(())
    }

    fn act(&self, name: &str, value: &str) -> Result<(), (i64, String)> {
        let count = || value.parse::<usize>().expect("a number");
        match name {
            "chunks" => {
                for at in 0..count() {
                    self.tell(text(&format!("chunk {at}")));
                }
            }
            "thought" => {
                self.tell(chunk("agent_thought_chunk", "Let me think about it"));
            }
            "tool" => self.tool("npm test", "completed", None),
            "tool_fail" => self.tool("npm test", "failed", None),
            "todo" => self.tell(json!({"sessionUpdate": "plan", "entries": [
                {"content": "Read", "priority": "medium", "status": "completed"},
                {"content": "Write", "priority": "medium", "status": "in_progress"},
                {"content": "Test", "priority": "medium", "status": "pending"},
            ]})),
            "permission" => self.permission(value == "subagent"),
            "plan" => self.plan(),
            "question" => self.question(),
            "withdraw" => self.withdraw(),
            "subagent" => {
                let agent = self.open_subagent();
                self.tool("npm run lint", "completed", Some(&agent));
                self.close_tool(&agent, "completed", None);
            }
            "read" => {
                let id = self.call_id();
                self.tell(json!({
                    "sessionUpdate": "tool_call", "toolCallId": id,
                    "title": format!("Read {value}"), "kind": "read",
                    "status": "in_progress", "_meta": {"toolName": "Read"},
                }));
                self.close_tool(&id, "completed", None);
            }
            "background" => {
                let of =
                    (value == "tool").then(|| self.open_tool("npm run dev", None));
                let id = self.call_id();
                let mut meta = json!({"background": true});
                if let Some(of) = &of {
                    meta["toolCall"] = json!(of);
                }
                self.tell(json!({
                    "sessionUpdate": "tool_call", "toolCallId": id,
                    "title": "npm run dev", "kind": "execute",
                    "status": "in_progress", "_meta": meta,
                }));
                if let Some(of) = of {
                    self.close_tool(&of, "completed", None);
                }
            }
            "usage" => self.tell(json!({
                "sessionUpdate": "usage_update",
                "used": count() * 2000, "size": 200_000,
            })),
            "pairs" => {
                for at in 0..count() {
                    self.tell(json!({
                        "sessionUpdate": "user_message_chunk",
                        "content": {"type": "text", "text": format!("Question {at}")},
                        "_meta": {"messageId": format!("pair-{at}")},
                    }));
                    self.tell(text(&format!("Answer {at}")));
                }
            }
            "hold" => self.wait(|| false),
            "edit" => self.edit(&self.file(value)),
            "write" => self.write(&self.file(value)),
            "until" => {
                let file = self.file(value);
                self.wait(|| file.exists());
            }
            "fail" => return Err((-32000, "Claude is overloaded".to_string())),
            "exit" => std::process::exit(value.parse().expect("a code")),
            "exit_when" => {
                let file = self.file(value);
                thread::spawn(move || {
                    while !file.exists() {
                        thread::sleep(LOOK);
                    }
                    std::process::exit(3);
                });
            }
            "exit_on" => {
                let mut state = self.agent.lock();
                state.stored.exit_on.push(value.to_string());
                self.agent.save(&state);
            }
            "refuse" => self.agent.lock().refused.push(value.to_string()),
            "renew" => self.agent.lock().renews = true,
            "output" => self.output(count()),
            "rewrite" => self.rewrite(&self.file(value)),
            "cost" => self.tell(json!({
                "sessionUpdate": "usage_update", "used": 2000, "size": 200_000,
                "cost": {"amount": count() as f64 / 100.0, "currency": "USD"},
            })),
            other => self.tell(text(&format!("unknown word +{other}"))),
        }
        Ok(())
    }

    /// The file `name` in the folder of the thread.
    fn file(&self, name: &str) -> PathBuf {
        let mut state = self.agent.lock();
        let cwd = find(&mut state, self.thread).map(|thread| thread.cwd.clone());
        Path::new(&cwd.unwrap_or_default()).join(name)
    }

    fn edit(&self, file: &Path) {
        let id = self.call_id();
        let text = std::fs::read_to_string(file).expect("a file to edit");
        let (old, rest) = text.split_once('\n').expect("a line");
        let new = format!("{old}, edited by {id}");
        std::fs::write(file, [&new, "\n", rest].concat()).expect("the edit");
        self.tell(json!({
            "sessionUpdate": "tool_call", "toolCallId": id,
            "title": format!("Edit {}", file.display()), "kind": "edit",
            "status": "in_progress", "_meta": {"toolName": "Edit"},
            "locations": [{"path": file}], "content": [
                {"type": "diff", "path": file, "oldText": old, "newText": new},
            ],
        }));
        self.tell(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": id,
            "status": "completed", "locations": [{"path": file, "line": 1}],
        }));
    }

    fn write(&self, file: &Path) {
        let id = self.call_id();
        let old = std::fs::read_to_string(file).ok();
        std::fs::write(file, WRITTEN_TEXT).expect("the file to write");
        self.tell(json!({
            "sessionUpdate": "tool_call", "toolCallId": id,
            "title": format!("Write {}", file.display()), "kind": "edit",
            "status": "in_progress", "_meta": {"toolName": "Write"},
            "locations": [{"path": file}], "content": [
                {"type": "diff", "path": file, "oldText": old, "newText": WRITTEN_TEXT},
            ],
        }));
        self.tell(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": id,
            "status": "completed",
        }));
    }

    fn rewrite(&self, file: &Path) {
        let id = self.call_id();
        let old = std::fs::read_to_string(file).expect("a file to rewrite");
        let new: String = (1..=REWRITTEN).map(|n| format!("new {n}\n")).collect();
        std::fs::write(file, &new).expect("the new text");
        self.tell(json!({
            "sessionUpdate": "tool_call", "toolCallId": id,
            "title": format!("Rewrite {}", file.display()), "kind": "edit",
            "status": "completed", "_meta": {"toolName": "Write"},
            "locations": [{"path": file}], "content": [
                {"type": "diff", "path": file, "oldText": old, "newText": new},
            ],
        }));
    }

    fn output(&self, lines: usize) {
        let id = self.open_tool("seq", None);
        let mut said: String = (1..lines).map(|n| format!("line {n}\n")).collect();
        said.push_str(&format!("\u{1b}[31mline {lines}\u{1b}[0m"));
        self.tell(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": id,
            "status": "completed", "content": [
                {"type": "content", "content": {"type": "text", "text": said}},
            ],
        }));
    }

    fn wait(&self, done: impl Fn() -> bool) {
        while !done() && !self.stop.load(Ordering::Acquire) {
            thread::sleep(LOOK);
        }
    }

    fn tell(&self, update: Value) {
        self.agent.tell(self.thread, update, None);
    }

    fn call_id(&self) -> String {
        format!("call-{}", self.agent.next_id())
    }

    /// Announces a tool call that runs `command`.
    fn open_tool(&self, command: &str, parent: Option<&str>) -> String {
        let id = self.call_id();
        self.agent.tell(
            self.thread,
            json!({
                "sessionUpdate": "tool_call", "toolCallId": id, "title": command,
                "kind": "execute", "status": "in_progress",
                "rawInput": {"command": command}, "_meta": {"toolName": "Bash"},
            }),
            parent,
        );
        id
    }

    fn close_tool(&self, id: &str, status: &str, parent: Option<&str>) {
        self.agent.tell(
            self.thread,
            json!({
                "sessionUpdate": "tool_call_update", "toolCallId": id,
                "status": status, "content": [
                    {"type": "content", "content": {"type": "text", "text": "done"}},
                ],
            }),
            parent,
        );
    }

    fn tool(&self, command: &str, status: &str, parent: Option<&str>) {
        let id = self.open_tool(command, parent);
        self.close_tool(&id, status, parent);
    }

    fn open_subagent(&self) -> String {
        let id = self.call_id();
        self.tell(json!({
            "sessionUpdate": "tool_call", "toolCallId": id,
            "title": "Check the style", "kind": "think", "status": "in_progress",
            "rawInput": {"prompt": "Look at the style of all files"},
            "_meta": {"toolName": "Agent"},
        }));
        let says = text("I look at the style");
        self.agent.tell(self.thread, says, Some(&id));
        id
    }

    /// Sends a request to the app. The answer comes to what is returned.
    fn ask(
        &self,
        method: &str,
        mut params: Value,
    ) -> (String, mpsc::Receiver<Value>) {
        let id = format!("ask-{}", self.agent.next_id());
        let (sender, answer) = mpsc::channel();
        params["thread"] = json!(self.thread);
        self.agent.status(self.thread, "waiting");
        self.agent.lock().waiting.insert(id.clone(), sender);
        write(json!({"id": id, "method": method, "params": params}));
        (id, answer)
    }

    fn take_back(&self, id: &str) {
        write(json!({"method": "$/cancelRequest", "params": {"id": id}}));
    }

    /// Asks and waits for the answer. When the turn is cancelled first, the request is taken
    /// back.
    fn answer(&self, method: &str, params: Value) -> Option<Value> {
        let (id, answer) = self.ask(method, params);
        let answer = loop {
            match answer.recv_timeout(LOOK) {
                Ok(answer) => break Some(answer),
                Err(_) if self.stop.load(Ordering::Acquire) => {
                    self.take_back(&id);
                    break None;
                }
                Err(_) => {}
            }
        };
        self.agent.status(self.thread, "working");
        let answer = answer?;
        if answer["outcome"] == "cancelled" {
            self.stop.store(true, Ordering::Release);
            return None;
        }
        Some(answer)
    }

    fn permission(&self, subagent: bool) {
        let parent = subagent.then(|| self.open_subagent());
        let parent = parent.as_deref();
        let id = self.open_tool("npm publish", parent);
        let mut params = permission_params(&id);
        if let Some(parent) = parent {
            params["parent"] = json!(parent);
        }
        let answer = self.answer("agent/permission", params);
        let chosen = answer.map(|answer| answer["optionId"].clone());
        let allowed = chosen.as_ref().is_some_and(|chosen| *chosen != "reject");
        let status = if allowed { "completed" } else { "failed" };
        self.close_tool(&id, status, parent);
        if let Some(chosen) = chosen.as_ref().and_then(Value::as_str) {
            self.tell(text(&format!("answer: {chosen}")));
        }
    }

    fn plan(&self) {
        let id = self.call_id();
        let plan = "# Fix the total\n\n1. Count the discount once.\n2. Add a test.";
        let call = json!({
            "toolCallId": id, "title": "Plan", "kind": "switch_mode",
            "rawInput": {"plan": plan}, "content": [
                {"type": "content", "content": {"type": "text", "text": plan}},
            ],
        });
        let mut shown = call.clone();
        shown["sessionUpdate"] = json!("tool_call");
        shown["status"] = json!("in_progress");
        shown["_meta"] = json!({"toolName": "ExitPlanMode"});
        self.tell(shown);
        let answer = self.answer(
            "agent/permission",
            json!({"toolCall": call, "options": [
                {"optionId": "auto", "name": "Yes", "kind": "allow_once"},
                {"optionId": "default", "name": "Yes, ask before edits", "kind": "allow_once"},
                {"optionId": "reject", "name": "No", "kind": "reject_once"},
            ]}),
        );
        if let Some(answer) = answer {
            let chosen = answer["optionId"].as_str().unwrap_or_default();
            let status = if chosen == "reject" {
                "failed"
            } else {
                "completed"
            };
            self.tell(json!({
                "sessionUpdate": "tool_call_update", "toolCallId": id,
                "status": status,
            }));
            self.tell(text(&format!("answer: {chosen}")));
        }
    }

    fn question(&self) {
        let id = self.call_id();
        self.tell(json!({
            "sessionUpdate": "tool_call", "toolCallId": id,
            "title": "Which currency?", "kind": "other", "status": "in_progress",
            "_meta": {"toolName": "AskUserQuestion"},
        }));
        let answer = self.answer(
            "agent/question",
            json!({"questions": [
                {
                    "question": "Which currency?", "header": "Currency",
                    "multiSelect": false, "options": [
                        {"label": "CZK", "description": "Czech koruna", "preview": "`100 Kč`"},
                        {"label": "EUR", "description": "Euro", "preview": "`4 €`"},
                    ],
                },
                {
                    "question": "Which shops?", "header": "Shops",
                    "multiSelect": true, "options": [
                        {"label": "Praha", "description": "The main one"},
                        {"label": "Brno", "description": "The new one"},
                    ],
                },
            ]}),
        );
        let status = if answer.is_some() {
            "completed"
        } else {
            "failed"
        };
        self.tell(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": id, "status": status,
        }));
        if let Some(answer) = answer {
            self.tell(text(&format!("answer: {}", answer["answers"])));
        }
    }

    fn withdraw(&self) {
        let id = self.open_tool("npm publish", None);
        let (asked, _answer) = self.ask("agent/permission", permission_params(&id));
        self.take_back(&asked);
        self.close_tool(&id, "failed", None);
        self.tell(text("never mind"));
    }
}

fn permission_params(id: &str) -> Value {
    json!({
        "toolCall": {
            "toolCallId": id, "title": "npm publish", "kind": "execute",
            "status": "pending", "rawInput": {"command": "npm publish"},
        },
        "options": [
            {"optionId": "allow", "name": "Yes", "kind": "allow_once"},
            {"optionId": "allow_always", "name": "Always", "kind": "allow_always"},
            {"optionId": "reject", "name": "No", "kind": "reject_once"},
        ],
    })
}
