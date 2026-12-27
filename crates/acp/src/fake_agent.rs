//! A scriptable fake ACP agent for tests (cargo feature `test-support`).
//!
//! It speaks enough of ACP version 1 to exercise a client and never talks to
//! any network service. It exists in two forms:
//!
//! * the binary `fake_acp_agent`, a drop-in replacement for the real agent
//!   command: `cargo build -p acp --features test-support --bin fake_acp_agent`
//!   puts it next to the other binaries of the target directory, where
//!   [`binary_path`] finds it;
//! * the function [`run`], for use over in-memory pipes or for wrapping in a
//!   binary of another crate.
//!
//! # Scripting
//!
//! Every prompt is a script. Words of the prompt text that start with `+` are
//! directives, executed in order; all other words are ignored. A prompt
//! without directives runs the default script given by `--script <text>` or
//! the environment variable `FAKE_ACP_SCRIPT`; without one it answers with a
//! single message chunk `You said: <prompt>` and stops with `end_turn`.
//!
//! | Directive | Effect |
//! |---|---|
//! | `+chunks:N` | N `agent_message_chunk`s `chunk 0` ... (default 3) |
//! | `+thought:N` | N `agent_thought_chunk`s `thought 0` ... (default 2) |
//! | `+delay:MS` | pause before each following streamed chunk (default 0) |
//! | `+sleep:MS` | pause once |
//! | `+echo` | one message chunk `You said: <prompt>` |
//! | `+tool` | `tool_call` (pending), update `in_progress`, update `completed` with a text and a diff |
//! | `+tool_fail` | the same, ending in `failed` |
//! | `+permission` | `tool_call` and `session/request_permission` with the options `allow`, `allow_always`, `reject`, `reject_always`; streams `pending 0..2` while waiting; then reports `permission:<option id>`, `permission:cancelled` or `permission:error` in a chunk. Allow completes the tool call, reject fails it, cancelled ends the turn with `cancelled` |
//! | `+write:PATH` | writes the fixed text [`WRITTEN_TEXT`] to the file PATH (relative to the agent's working directory) and reports it as a `tool_call` of kind `edit` with a location, ending `completed` with a diff (or `failed` when the file cannot be written) |
//! | `+plan` | a `plan` with three entries |
//! | `+updates` | one each of `user_message_chunk`, `available_commands_update`, `current_mode_update`, `config_option_update`, `usage_update`, `session_info_update`, and the extension notification `_fake/ping` |
//! | `+forever` / `+forever:MS` | a chunk `tick N` every 5 ms (every MS milliseconds) until `session/cancel`, then stop reason `cancelled` |
//! | `+stderr:TEXT` | writes TEXT (underscores become spaces) to stderr |
//! | `+garbage` | writes non-JSON, invalid UTF-8, empty, non-object and id-less lines, a response with an unknown id, then a valid chunk `after garbage` terminated by `\r\n` |
//! | `+unknown_update` | a `session/update` of the unknown kind `frobnicate` |
//! | `+unknown_request` | calls `fs/read_text_file` and reports `unknown_request:error:<code>` or `unknown_request:result` in a chunk |
//! | `+big:N` | one message chunk with N bytes of text |
//! | `+spawn_child` | (Unix) starts `sleep 600` and reports `child:<pid>` in a chunk |
//! | `+stop:REASON` | stop reason of the turn (default `end_turn`) |
//! | `+error` / `+auth_required` | the prompt fails with JSON-RPC error -32603 / -32000 |
//! | `+exit:CODE` / `+crash` | the process exits immediately with CODE / 3, without answering |
//! | `+hang` | never answers and ignores the end of stdin; the process must be killed |
//!
//! `--on-start <text>` / `FAKE_ACP_ON_START` runs directives once at start,
//! before any request is read (useful: `+stderr:...`, `+exit:N`, `+hang`,
//! `+garbage`).
//!
//! Turns are processed one at a time; prompts that arrive during a turn are
//! queued. When stdin ends the agent exits with code 0. If the environment
//! variable `FAKE_ACP_EXIT_MARKER` names a file, the agent writes
//! [`EXIT_MARKER_TEXT`] to it on that way out (and on no other), so a test
//! can tell that the agent was asked to stop and was not killed.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

/// Environment variable with the default script, see the module docs.
pub(crate) const SCRIPT_ENV: &str = "FAKE_ACP_SCRIPT";
/// Environment variable with the start-up directives, see the module docs.
pub(crate) const ON_START_ENV: &str = "FAKE_ACP_ON_START";
/// Environment variable that overrides what [`binary_path`] returns.
pub(crate) const BINARY_ENV: &str = "FAKE_ACP_AGENT_BIN";

/// Environment variable with the path of the file the agent writes when it
/// exits because its input ended, see the module docs.
pub const EXIT_MARKER_ENV: &str = "FAKE_ACP_EXIT_MARKER";
/// What is written to the file named by [`EXIT_MARKER_ENV`].
pub const EXIT_MARKER_TEXT: &str = "stopped: input ended\n";
/// What the `+write:PATH` directive writes to the file.
pub const WRITTEN_TEXT: &str = "written by the fake agent\n";

/// Behaviour of the fake agent that is not controlled by the prompt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    /// Script for prompts that contain no directive.
    pub script: Option<String>,
    /// Directives to run once at start.
    pub on_start: Option<String>,
    /// File to write [`EXIT_MARKER_TEXT`] to when the agent exits because
    /// its input ended.
    pub exit_marker: Option<PathBuf>,
}

impl Config {
    /// Reads [`SCRIPT_ENV`] and [`ON_START_ENV`], then lets the command line
    /// arguments `--script <text>` and `--on-start <text>` override them.
    pub fn from_env_and_args(args: impl IntoIterator<Item = String>) -> Self {
        // An unset (or non-Unicode) variable simply means "not configured".
        let mut config = Self {
            script: std::env::var(SCRIPT_ENV).ok(),
            on_start: std::env::var(ON_START_ENV).ok(),
            exit_marker: std::env::var_os(EXIT_MARKER_ENV).map(PathBuf::from),
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--script" => config.script = args.next(),
                "--on-start" => config.on_start = args.next(),
                _ => {}
            }
        }
        config
    }
}

/// Locates the `fake_acp_agent` binary for tests of any crate in the
/// workspace.
///
/// Returns the path in [`BINARY_ENV`] if that is set; otherwise looks in the
/// directory of the running test executable and up to five of its parents
/// (binaries live in `target/<profile>`; test executables in
/// `target/<profile>/deps` or, with newer cargo, in
/// `target/<profile>/build/<package>/<hash>/out`).
/// `None` means the binary has not been built: run
/// `cargo build -p acp --features test-support --bin fake_acp_agent` first.
pub fn binary_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(BINARY_ENV) {
        return Some(PathBuf::from(path));
    }
    let name = format!("fake_acp_agent{}", std::env::consts::EXE_SUFFIX);
    // Without a known executable path there is nowhere to look: `None`.
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .skip(1)
        .take(6)
        .map(|dir| dir.join(&name))
        .find(|candidate| candidate.is_file())
}

/// Session name used while the start-up directives run.
const STARTUP_SESSION: &str = "startup";

/// How a turn ends.
enum TurnEnd {
    Stop(String),
    Error(i64, &'static str),
    Exit(i32),
}

struct Agent<W: Write, E: Write> {
    out: W,
    err: E,
    incoming: Receiver<Value>,
    /// Prompts that arrived while a turn was running.
    deferred: VecDeque<Value>,
    /// Responses to requests this agent sent, by id.
    responses: HashMap<u64, Value>,
    cancelled: HashSet<String>,
    default_script: Option<String>,
    next_session: u64,
    next_request: u64,
    next_tool: u64,
    /// Stdin ended or stdout broke: stop as soon as possible.
    disconnected: bool,
}

/// Runs the fake agent until its input ends or a directive makes it exit, and
/// returns the exit code.
///
/// `input` and `output` play the roles of stdin and stdout. With the `+hang`
/// directive this function never returns.
pub fn run<R, W, E>(input: R, output: W, stderr: E, config: Config) -> i32
where
    R: Read + Send + 'static,
    W: Write,
    E: Write,
{
    let (sender, incoming) = mpsc::channel();
    let reader = thread::Builder::new()
        .name("fake-acp-agent-stdin".to_string())
        .spawn(move || {
            for line in BufReader::new(input).lines() {
                let Ok(line) = line else { break };
                // The fake agent only understands well-formed input.
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if sender.send(value).is_err() {
                    break;
                }
            }
        });
    if reader.is_err() {
        return 70;
    }
    let mut agent = Agent {
        out: output,
        err: stderr,
        incoming,
        deferred: VecDeque::new(),
        responses: HashMap::new(),
        cancelled: HashSet::new(),
        default_script: config.script,
        next_session: 0,
        next_request: 0,
        next_tool: 0,
        disconnected: false,
    };
    if let Some(on_start) = config.on_start {
        match agent.run_script(STARTUP_SESSION, &on_start, &on_start) {
            TurnEnd::Exit(code) => return code,
            TurnEnd::Stop(_) | TurnEnd::Error(..) => {}
        }
    }
    let code = agent.serve();
    if agent.disconnected
        && let Some(marker) = config.exit_marker
    {
        // A test agent has nobody to report a failure to; the test that
        // waits for the marker fails instead.
        let _ = std::fs::write(marker, EXIT_MARKER_TEXT);
    }
    code
}

impl<W: Write, E: Write> Agent<W, E> {
    fn serve(&mut self) -> i32 {
        loop {
            if self.disconnected {
                return 0;
            }
            let message = match self.deferred.pop_front() {
                Some(message) => message,
                None => match self.incoming.recv() {
                    Ok(message) => message,
                    Err(_) => {
                        self.disconnected = true;
                        return 0;
                    }
                },
            };
            if let Some(code) = self.handle(message, false) {
                return code;
            }
        }
    }

    fn write_raw(&mut self, bytes: &[u8]) {
        let written = self.out.write_all(bytes).and_then(|()| self.out.flush());
        if written.is_err() {
            self.disconnected = true;
        }
    }

    fn send(&mut self, message: Value) {
        let mut line = message.to_string();
        line.push('\n');
        self.write_raw(line.as_bytes());
    }

    fn respond(&mut self, id: &Value, result: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn respond_error(&mut self, id: &Value, code: i64, message: &str) {
        self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": code, "message": message},
        }));
    }

    fn update(&mut self, session: &str, update: Value) {
        self.send(json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {"sessionId": session, "update": update},
        }));
    }

    fn chunk(&mut self, session: &str, kind: &str, text: &str) {
        self.update(
            session,
            json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}}),
        );
    }

    fn message(&mut self, session: &str, text: &str) {
        self.chunk(session, "agent_message_chunk", text);
    }

    /// Handles one incoming message. `in_turn` defers prompts instead of
    /// running them. Returns an exit code when the agent must stop.
    fn handle(&mut self, message: Value, in_turn: bool) -> Option<i32> {
        let id = message.get("id").cloned().filter(|id| !id.is_null());
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            // A response to one of our requests.
            if let Some(id) = id.as_ref().and_then(Value::as_u64) {
                self.responses.insert(id, message);
            }
            return None;
        };
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let Some(id) = id else {
            if method == "session/cancel"
                && let Some(session) =
                    params.get("sessionId").and_then(Value::as_str)
            {
                self.cancelled.insert(session.to_string());
            }
            return None;
        };
        match method {
            "initialize" => {
                let requested = params
                    .get("protocolVersion")
                    .and_then(Value::as_u64)
                    .unwrap_or(1);
                self.respond(
                    &id,
                    json!({
                        "protocolVersion": requested.min(1),
                        "agentCapabilities": {
                            "loadSession": false,
                            "promptCapabilities": {
                                "image": true,
                                "embeddedContext": true,
                            },
                        },
                        "authMethods": [],
                        "agentInfo": {
                            "name": "fake-acp-agent",
                            "title": "Fake ACP Agent",
                            "version": env!("CARGO_PKG_VERSION"),
                        },
                    }),
                );
            }
            "authenticate" => self.respond(&id, json!({})),
            "session/new" => {
                let absolute = params
                    .get("cwd")
                    .and_then(Value::as_str)
                    .is_some_and(|cwd| std::path::Path::new(cwd).is_absolute());
                if !absolute {
                    self.respond_error(&id, -32602, "cwd must be an absolute path");
                    return None;
                }
                self.next_session += 1;
                let session = format!("fake-session-{}", self.next_session);
                self.respond(
                    &id,
                    json!({
                        "sessionId": session,
                        "modes": {
                            "currentModeId": "default",
                            "availableModes": [
                                {"id": "default", "name": "Default"},
                                {"id": "plan", "name": "Plan", "description": "Plan only"},
                            ],
                        },
                        "configOptions": [fake_config_option("fake-model")],
                    }),
                );
            }
            "session/set_mode" => {
                let session = params.get("sessionId").and_then(Value::as_str);
                let mode = params.get("modeId").and_then(Value::as_str);
                match (session, mode) {
                    (Some(session), Some(mode @ ("default" | "plan"))) => {
                        self.respond(&id, json!({}));
                        self.update(
                            session,
                            json!({
                                "sessionUpdate": "current_mode_update",
                                "currentModeId": mode,
                            }),
                        );
                    }
                    _ => self.respond_error(&id, -32602, "unknown session or mode"),
                }
            }
            "session/set_config_option" => {
                let value = params.get("value").and_then(Value::as_str);
                let value = value.unwrap_or("fake-model").to_string();
                self.respond(
                    &id,
                    json!({"configOptions": [fake_config_option(&value)]}),
                );
            }
            "session/prompt" => {
                if in_turn {
                    self.deferred.push_back(message);
                    return None;
                }
                let session = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let text = prompt_text(&params);
                let script = if has_directive(&text) {
                    text.clone()
                } else {
                    self.default_script.clone().unwrap_or_default()
                };
                self.cancelled.remove(&session);
                match self.run_script(&session, &script, &text) {
                    TurnEnd::Stop(reason) => {
                        self.respond(&id, json!({"stopReason": reason}));
                    }
                    TurnEnd::Error(code, text) => {
                        self.respond_error(&id, code, text)
                    }
                    TurnEnd::Exit(code) => return Some(code),
                }
                self.cancelled.remove(&session);
            }
            other => {
                self.respond_error(
                    &id,
                    -32601,
                    &format!("Method not found: {other}"),
                );
            }
        }
        None
    }

    /// Processes incoming messages for `duration` (at least once, without
    /// waiting, when it is zero).
    fn pump(&mut self, duration: Duration) {
        let deadline = Instant::now() + duration;
        loop {
            let now = Instant::now();
            let message = if now >= deadline {
                match self.incoming.try_recv() {
                    Ok(message) => message,
                    Err(mpsc::TryRecvError::Empty) => return,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.disconnected = true;
                        return;
                    }
                }
            } else {
                match self.incoming.recv_timeout(deadline - now) {
                    Ok(message) => message,
                    Err(RecvTimeoutError::Timeout) => return,
                    Err(RecvTimeoutError::Disconnected) => {
                        self.disconnected = true;
                        return;
                    }
                }
            };
            // Exit codes only come from prompts, which are deferred here.
            self.handle(message, true);
        }
    }

    /// Sends a request to the client and waits for the response.
    fn call(&mut self, method: &str, params: Value) -> Option<Value> {
        self.next_request += 1;
        let id = self.next_request;
        self.send(
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        );
        self.wait_response(id)
    }

    fn wait_response(&mut self, id: u64) -> Option<Value> {
        loop {
            if let Some(response) = self.responses.remove(&id) {
                return Some(response);
            }
            if self.disconnected {
                return None;
            }
            self.pump(Duration::from_millis(5));
        }
    }

    fn run_script(&mut self, session: &str, script: &str, prompt: &str) -> TurnEnd {
        let directives = directives(script);
        if directives.is_empty() {
            self.message(session, &format!("You said: {prompt}"));
            return TurnEnd::Stop("end_turn".to_string());
        }
        let mut delay = Duration::ZERO;
        let mut stop = "end_turn".to_string();
        let mut error = None;
        for (name, arg) in directives {
            // Start-up directives run before any request is looked at.
            if session != STARTUP_SESSION {
                self.pump(Duration::ZERO);
            }
            if self.disconnected {
                return TurnEnd::Exit(0);
            }
            if self.cancelled.contains(session) {
                return TurnEnd::Stop("cancelled".to_string());
            }
            let count = |default: usize| arg.parse::<usize>().unwrap_or(default);
            match name {
                "chunks" => {
                    for index in 0..count(3) {
                        self.pump(delay);
                        self.message(session, &format!("chunk {index}"));
                    }
                }
                "thought" => {
                    for index in 0..count(2) {
                        self.pump(delay);
                        self.chunk(
                            session,
                            "agent_thought_chunk",
                            &format!("thought {index}"),
                        );
                    }
                }
                "delay" => delay = Duration::from_millis(count(0) as u64),
                "sleep" => self.pump(Duration::from_millis(count(0) as u64)),
                "echo" => self.message(session, &format!("You said: {prompt}")),
                "tool" => self.tool(session, true),
                "tool_fail" => self.tool(session, false),
                "write" => self.write_file(session, arg),
                "permission" => {
                    if self.permission(session) {
                        return TurnEnd::Stop("cancelled".to_string());
                    }
                }
                "plan" => self.update(
                    session,
                    json!({
                        "sessionUpdate": "plan",
                        "entries": [
                            {"content": "Read the code", "priority": "high", "status": "completed"},
                            {"content": "Change the code", "priority": "medium", "status": "in_progress"},
                            {"content": "Run the tests", "priority": "low", "status": "pending"},
                        ],
                    }),
                ),
                "updates" => self.misc_updates(session),
                "forever" => {
                    let mut tick = 0u64;
                    let interval = Duration::from_millis(count(5) as u64);
                    loop {
                        self.message(session, &format!("tick {tick}"));
                        tick += 1;
                        self.pump(interval);
                        if self.disconnected {
                            return TurnEnd::Exit(0);
                        }
                        if self.cancelled.contains(session) {
                            return TurnEnd::Stop("cancelled".to_string());
                        }
                    }
                }
                "stderr" => {
                    let line = format!("{}\n", arg.replace('_', " "));
                    // Stderr of a test agent: nothing to report a failure to.
                    let _ = self.err.write_all(line.as_bytes());
                    let _ = self.err.flush();
                }
                "garbage" => {
                    self.write_raw(b"this is not json\n");
                    self.write_raw(b"\xff\xfe invalid utf-8 \xc3\x28\n");
                    self.write_raw(b"\n");
                    self.write_raw(b"   \r\n");
                    self.write_raw(b"42\n");
                    self.write_raw(b"[1, 2]\n");
                    self.write_raw(b"{\"jsonrpc\":\"2.0\"}\n");
                    self.write_raw(b"{\"jsonrpc\":\"2.0\",\"id\":999999,\"result\":{}}\n");
                    self.write_raw(b"{\"jsonrpc\":\"2.0\",\"method\":17}\n");
                    self.write_raw(
                        b"{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"update\":{}}}\n",
                    );
                    let line = json!({
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {"sessionId": session, "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": {"type": "text", "text": "after garbage"},
                        }},
                    });
                    self.write_raw(format!("{line}\r\n").as_bytes());
                }
                "unknown_update" => self.update(
                    session,
                    json!({"sessionUpdate": "frobnicate", "level": 11}),
                ),
                "unknown_request" => {
                    let response = self.call(
                        "fs/read_text_file",
                        json!({"sessionId": session, "path": "/etc/hosts"}),
                    );
                    let Some(response) = response else {
                        return TurnEnd::Exit(0);
                    };
                    let text = match response.pointer("/error/code") {
                        Some(code) => format!("unknown_request:error:{code}"),
                        None => "unknown_request:result".to_string(),
                    };
                    self.message(session, &text);
                }
                "big" => {
                    let text = "x".repeat(count(1024 * 1024));
                    self.message(session, &text);
                }
                "spawn_child" => {
                    let child = std::process::Command::new("sleep")
                        .arg("600")
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn();
                    let text = match child {
                        Ok(child) => format!("child:{}", child.id()),
                        Err(err) => format!("child:error:{err}"),
                    };
                    self.message(session, &text);
                }
                "stop" => stop = arg.to_string(),
                "error" => error = Some((-32603, "scripted failure")),
                "auth_required" => error = Some((-32000, "Authentication required")),
                "exit" => return TurnEnd::Exit(arg.parse().unwrap_or(1)),
                "crash" => return TurnEnd::Exit(3),
                "hang" => loop {
                    thread::sleep(Duration::from_secs(3600));
                },
                _ => {}
            }
        }
        if self.disconnected {
            return TurnEnd::Exit(0);
        }
        match error {
            Some((code, text)) => TurnEnd::Error(code, text),
            None => TurnEnd::Stop(stop),
        }
    }

    fn next_tool_id(&mut self) -> String {
        self.next_tool += 1;
        format!("tool-{}", self.next_tool)
    }

    fn tool(&mut self, session: &str, succeed: bool) {
        let id = self.next_tool_id();
        self.update(
            session,
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": id,
                "title": "Edit /tmp/demo.txt",
                "kind": "edit",
                "status": "pending",
                "locations": [{"path": "/tmp/demo.txt", "line": 1}],
                "rawInput": {"file_path": "/tmp/demo.txt"},
            }),
        );
        self.update(
            session,
            json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": id,
                "status": "in_progress",
            }),
        );
        let update = if succeed {
            json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": id,
                "status": "completed",
                "content": [
                    {"type": "content", "content": {"type": "text", "text": "edited 1 line"}},
                    {"type": "diff", "path": "/tmp/demo.txt", "oldText": "old\n", "newText": "new\n"},
                ],
                "rawOutput": {"ok": true},
            })
        } else {
            json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": id,
                "status": "failed",
                "content": [
                    {"type": "content", "content": {"type": "text", "text": "file not found"}},
                ],
            })
        };
        self.update(session, update);
    }

    /// Writes [`WRITTEN_TEXT`] to `path` (relative to the working directory)
    /// and reports it as an edit with a location and a diff.
    fn write_file(&mut self, session: &str, path: &str) {
        let id = self.next_tool_id();
        // Without a working directory the relative path is all there is.
        let path = std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| PathBuf::from(path));
        let shown = path.display().to_string();
        self.update(
            session,
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": id,
                "title": format!("Write {shown}"),
                "kind": "edit",
                "status": "in_progress",
                "locations": [{"path": shown, "line": 1}],
                "rawInput": {"file_path": shown},
            }),
        );
        // A file that is not there yet has no old text.
        let old = std::fs::read_to_string(&path).ok();
        let update = match std::fs::write(&path, WRITTEN_TEXT) {
            Ok(()) => json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": id,
                "status": "completed",
                "content": [
                    {"type": "diff", "path": shown, "oldText": old, "newText": WRITTEN_TEXT},
                ],
            }),
            Err(err) => json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": id,
                "status": "failed",
                "content": [
                    {"type": "content", "content": {"type": "text", "text": err.to_string()}},
                ],
            }),
        };
        self.update(session, update);
    }

    /// Runs the permission scenario; returns whether the turn was cancelled.
    fn permission(&mut self, session: &str) -> bool {
        let id = self.next_tool_id();
        self.update(
            session,
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": id,
                "title": "Run `rm -rf build`",
                "kind": "execute",
                "status": "pending",
                "rawInput": {"command": "rm -rf build"},
            }),
        );
        self.next_request += 1;
        let request = self.next_request;
        self.send(json!({
            "jsonrpc": "2.0",
            "id": request,
            "method": "session/request_permission",
            "params": {
                "sessionId": session,
                "toolCall": {
                    "toolCallId": id,
                    "title": "Run `rm -rf build`",
                    "kind": "execute",
                    "status": "pending",
                    "content": [
                        {"type": "content", "content": {"type": "text", "text": "rm -rf build"}},
                    ],
                },
                "options": [
                    {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                    {"optionId": "allow_always", "name": "Always allow", "kind": "allow_always"},
                    {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
                    {"optionId": "reject_always", "name": "Never allow", "kind": "reject_always"},
                ],
            },
        }));
        // A real agent keeps streaming while the user decides.
        for index in 0..3 {
            self.message(session, &format!("pending {index}"));
        }
        let Some(response) = self.wait_response(request) else {
            return false;
        };
        let outcome = response.pointer("/result/outcome/outcome");
        let option = response.pointer("/result/outcome/optionId");
        match (
            outcome.and_then(Value::as_str),
            option.and_then(Value::as_str),
        ) {
            (Some("selected"), Some(option)) => {
                self.message(session, &format!("permission:{option}"));
                let status = if option.starts_with("allow") {
                    "completed"
                } else {
                    "failed"
                };
                self.update(
                    session,
                    json!({
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": id,
                        "status": status,
                    }),
                );
                false
            }
            (Some("cancelled"), _) => {
                self.message(session, "permission:cancelled");
                true
            }
            _ => {
                self.message(session, "permission:error");
                false
            }
        }
    }

    fn misc_updates(&mut self, session: &str) {
        self.chunk(session, "user_message_chunk", "replayed user message");
        self.update(
            session,
            json!({
                "sessionUpdate": "available_commands_update",
                "availableCommands": [
                    {"name": "compact", "description": "Compact the conversation"},
                    {"name": "review", "description": "Review code", "input": {"hint": "what to review"}},
                ],
            }),
        );
        self.update(
            session,
            json!({"sessionUpdate": "current_mode_update", "currentModeId": "plan"}),
        );
        self.update(
            session,
            json!({
                "sessionUpdate": "config_option_update",
                "configOptions": [fake_config_option("fake-model-2")],
            }),
        );
        self.update(
            session,
            json!({
                "sessionUpdate": "usage_update",
                "used": 1234,
                "size": 200000,
                "cost": {"amount": 0.25, "currency": "USD"},
            }),
        );
        self.update(
            session,
            json!({
                "sessionUpdate": "session_info_update",
                "title": "Fake session",
                "updatedAt": "2026-01-01T00:00:00Z",
                "_meta": {"fake": true},
            }),
        );
        self.send(json!({
            "jsonrpc": "2.0",
            "method": "_fake/ping",
            "params": {"sessionId": session},
        }));
    }
}

fn fake_config_option(current: &str) -> Value {
    json!({
        "id": "model",
        "name": "Model",
        "category": "model",
        "type": "select",
        "currentValue": current,
        "options": [
            {"value": "fake-model", "name": "Fake Model"},
            {"value": "fake-model-2", "name": "Fake Model 2"},
        ],
    })
}

/// Concatenates the text blocks of a prompt.
fn prompt_text(params: &Value) -> String {
    params
        .get("prompt")
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

/// Splits a script into `(name, argument)` pairs.
fn directives(script: &str) -> Vec<(&str, &str)> {
    script
        .split_whitespace()
        .filter_map(|word| word.strip_prefix('+'))
        .filter(|word| !word.is_empty())
        .map(|word| word.split_once(':').unwrap_or((word, "")))
        .collect()
}

fn has_directive(text: &str) -> bool {
    !directives(text).is_empty()
}
