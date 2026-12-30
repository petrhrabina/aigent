//! The process with the SDK and JSON-RPC over its pipes. Nothing here is public: once there is an
//! SDK for Rust, this file and `program.rs` go away and applications do not notice.

use std::{
    collections::HashMap,
    io::{self, BufRead, BufReader, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        mpsc::{self, Receiver, Sender},
    },
    thread,
};

use futures::channel::{mpsc::UnboundedSender, oneshot};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json, value::RawValue};

use crate::{
    Elicitation, Error, Event, Message, Permission, Result, dropped,
    program::VERSION,
    tool::{Handler, Tool},
};

const PROTOCOL_VERSION: u32 = 1;

/// The running sidecar. Clones share one process, which ends when the last of them is dropped.
#[derive(Clone)]
pub(crate) struct Sidecar(Arc<Inner>);

struct Inner {
    outgoing: Sender<Vec<u8>>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    has_ended: bool,
    last_id: u64,
    sessions: HashMap<String, Listener>,
    waiting: HashMap<u64, Answer>,
}

struct Listener {
    feed: Arc<Feed>,
    tools: HashMap<String, Handler>,
}

/// Where the events of a session go. It outlives the process when a message is edited.
pub(crate) struct Feed {
    /// Id of the conversation, as Claude Code said it last.
    conversation: Mutex<Option<String>>,
    /// Missing after the session was closed, which ends the stream.
    events: Mutex<Option<UnboundedSender<Event>>>,
}

impl Feed {
    pub(crate) fn new(
        conversation: Option<String>,
        events: UnboundedSender<Event>,
    ) -> Self {
        Self {
            conversation: Mutex::new(conversation),
            events: Mutex::new(Some(events)),
        }
    }

    pub(crate) fn conversation(&self) -> Option<String> {
        lock(&self.conversation).clone()
    }

    pub(crate) fn set_conversation(&self, id: Option<String>) {
        *lock(&self.conversation) = id;
    }

    pub(crate) fn is_closed(&self) -> bool {
        lock(&self.events).is_none()
    }

    pub(crate) fn close(&self, error: Option<String>) {
        let events = lock(&self.events).take();

        if let Some(events) = events {
            dropped::unsent(
                events.unbounded_send(Event::Closed(error)),
                "nobody reads that the sidecar has closed",
            );
        }
    }

    fn send(&self, event: Event) {
        if let Event::Message(message) = &event
            && let Some(id) = message.session_id().filter(|id| !id.is_empty())
        {
            let mut conversation = lock(&self.conversation);

            if conversation.as_deref() != Some(id) {
                *conversation = Some(id.to_owned());
            }
        }

        let events = lock(&self.events).clone();

        // An event nobody reads is dropped here, outside the locks: a permission answers itself.
        if let Some(events) = events {
            dropped::unsent(
                events.unbounded_send(event),
                "nobody reads the events of the sidecar any more",
            );
        }
    }
}

/// Where an answer goes, still as text: only the one who waits knows its type.
type Answer = oneshot::Sender<Result<Box<RawValue>>>;

#[derive(Deserialize)]
struct Incoming<'line> {
    id: Option<u64>,
    method: Option<&'line str>,
    #[serde(borrow)]
    params: Option<&'line RawValue>,
    #[serde(borrow)]
    result: Option<&'line RawValue>,
    error: Option<Refusal>,
}

#[derive(Deserialize)]
struct Refusal {
    message: String,
}

#[derive(Deserialize)]
struct MessageParams<'line> {
    session: &'line str,
    message: Message,
}

#[derive(Deserialize)]
struct ClosedParams<'line> {
    session: &'line str,
    error: Option<String>,
}

#[derive(Deserialize)]
struct PermissionParams<'line> {
    session: &'line str,
    #[serde(flatten)]
    permission: Permission,
}

#[derive(Deserialize)]
struct ElicitationParams<'line> {
    session: &'line str,
    #[serde(flatten)]
    elicitation: Elicitation,
}

#[derive(Deserialize)]
struct ToolParams<'line> {
    session: &'line str,
    name: String,
    input: Value,
}

/// What the sidecar says of itself.
#[derive(Deserialize)]
struct Greeting {
    version: String,
}

#[derive(Deserialize)]
struct CancelParams {
    id: u64,
}

impl Sidecar {
    /// Starts the process and checks that it is the version this crate was built with, and that both
    /// sides speak the same version of the protocol.
    /// The environment and stderr of the process are those of the command.
    pub(crate) async fn start(mut command: Command) -> Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take().ok_or(Error::Ended)?;
        let stdout = child.stdout.take().ok_or(Error::Ended)?;
        let (outgoing, lines) = mpsc::channel();
        let sidecar = Self(Arc::new(Inner {
            outgoing,
            state: Mutex::default(),
        }));
        let inner = Arc::downgrade(&sidecar.0);

        thread::spawn(move || write(stdin, &lines));
        thread::spawn(move || read(stdout, child, &inner));

        let Greeting { version } = sidecar
            .request("initialize", json!({ "protocolVersion": PROTOCOL_VERSION }))
            .await?;

        if version != VERSION {
            return Err(Error::Version(version));
        }

        Ok(sidecar)
    }

    pub(crate) async fn request<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
    ) -> Result<T> {
        let (sender, answer) = oneshot::channel();

        self.post(method, &params, Some(sender))?;

        let answer = answer.await.map_err(|_| Error::Ended)??;

        Ok(serde_json::from_str(answer.get())?)
    }

    pub(crate) fn has_ended(&self) -> bool {
        self.0.state().has_ended
    }

    /// Sends a request. Without a sender nobody waits for the answer.
    pub(crate) fn post(
        &self,
        method: &str,
        params: &Value,
        sender: Option<Answer>,
    ) -> Result<()> {
        let mut state = self.0.state();

        if state.has_ended {
            return Err(Error::Ended);
        }

        state.last_id += 1;

        let id = state.last_id;

        if let Some(sender) = sender {
            state.waiting.insert(id, sender);
        }

        // Sent under the lock, so requests go out in the order of their ids.
        self.send(json!({ "id": id, "method": method, "params": params }))
    }

    pub(crate) fn respond(&self, id: u64, result: &Value) {
        // When the sidecar is gone, nobody waits for the answer.
        dropped::failed(
            self.send(json!({ "id": id, "result": result })),
            "an answer to the sidecar was not sent",
        );
    }

    pub(crate) fn listen(&self, session: &str, feed: Arc<Feed>, tools: &[Tool]) {
        let tools = tools
            .iter()
            .map(|tool| (tool.name.clone(), Arc::clone(&tool.handler)))
            .collect();

        self.0
            .state()
            .sessions
            .insert(session.to_owned(), Listener { feed, tools });
    }

    pub(crate) fn forget(&self, session: &str) {
        let listener = self.0.state().sessions.remove(session);

        // Only now, without the lock: a tool may own another session, which takes the lock too.
        drop(listener);
    }

    fn send(&self, mut message: Value) -> Result<()> {
        message["jsonrpc"] = "2.0".into();

        let mut line = serde_json::to_vec(&message)?;

        line.push(b'\n');
        self.0.outgoing.send(line).map_err(|_| Error::Ended)
    }

    fn receive(&self, line: &[u8]) -> serde_json::Result<()> {
        let message: Incoming = serde_json::from_slice(line)?;
        let params = message.params.map_or("null", RawValue::get);

        match (message.method, message.id) {
            (None, Some(id)) => self.settle(id, message.error, message.result),
            // The sidecar did not understand a line, which would be an error in this file.
            (None, None) => {
                if let Some(Refusal { message }) = message.error {
                    eprintln!("The sidecar refused a message: {message}");
                }
            }
            (Some("session/message"), _) => {
                let MessageParams { session, message } =
                    serde_json::from_str(params)?;

                self.emit(session, Event::Message(message));
            }
            (Some("session/closed"), _) => {
                let ClosedParams { session, error } = serde_json::from_str(params)?;

                if let Some(feed) = self.feed(session) {
                    feed.close(error);
                }
                self.forget(session);
            }
            (Some("session/permission"), Some(id)) => {
                let PermissionParams {
                    session,
                    permission,
                } = serde_json::from_str(params)?;

                self.emit(
                    session,
                    Event::Permission(permission.asked(Reply::new(self, id))),
                );
            }
            (Some("session/elicitation"), Some(id)) => {
                let ElicitationParams {
                    session,
                    elicitation,
                } = serde_json::from_str(params)?;

                self.emit(
                    session,
                    Event::Elicitation(elicitation.asked(Reply::new(self, id))),
                );
            }
            (Some("session/tool"), Some(id)) => {
                self.call_tool(id, serde_json::from_str(params)?);
            }
            (Some("$/cancelRequest"), _) => {
                let CancelParams { id } = serde_json::from_str(params)?;

                self.withdraw(id);
            }
            (Some(method), Some(id)) => {
                let error = json!({ "code": -32601, "message": format!("Unknown method: {method}") });

                dropped::failed(
                    self.send(json!({ "id": id, "error": error })),
                    "an answer to the sidecar was not sent",
                );
            }
            (Some(_), None) => {}
        }

        Ok(())
    }

    fn settle(&self, id: u64, error: Option<Refusal>, result: Option<&RawValue>) {
        let Some(sender) = self.0.state().waiting.remove(&id) else {
            return;
        };
        let answer = match (error, result) {
            (Some(Refusal { message }), _) => Err(Error::Refused(message)),
            (None, Some(result)) => Ok(result.to_owned()),
            (None, None) => Ok(RawValue::NULL.to_owned()),
        };

        dropped::unsent(
            sender.send(answer),
            "the one who asked has stopped waiting for the answer",
        );
    }

    fn feed(&self, session: &str) -> Option<Arc<Feed>> {
        let state = self.0.state();

        state
            .sessions
            .get(session)
            .map(|listener| Arc::clone(&listener.feed))
    }

    fn emit(&self, session: &str, event: Event) {
        if let Some(feed) = self.feed(session) {
            feed.send(event);
        }
    }

    /// The sidecar does not say which session took the request back, so all of them hear it.
    fn withdraw(&self, id: u64) {
        for listener in self.0.state().sessions.values() {
            listener.feed.send(Event::Withdrawn(id));
        }
    }

    fn call_tool(
        &self,
        id: u64,
        ToolParams {
            session,
            name,
            input,
        }: ToolParams,
    ) {
        let handler = self
            .0
            .state()
            .sessions
            .get(session)
            .and_then(|listener| listener.tools.get(&name).cloned());
        let Some(handler) = handler else {
            self.respond(
                id,
                &json!({ "text": format!("Unknown tool: {name}"), "isError": true }),
            );
            return;
        };
        let sidecar = self.clone();

        thread::spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(|| handler(input)))
                .unwrap_or_else(|_| Err("The tool has crashed".to_owned()));
            let is_error = result.is_err();
            let (Ok(text) | Err(text)) = result;

            sidecar.respond(id, &json!({ "text": text, "isError": is_error }));
        });
    }
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn end(&self) {
        let (sessions, waiting) = {
            let mut state = self.state();

            state.has_ended = true;
            (
                std::mem::take(&mut state.sessions),
                std::mem::take(&mut state.waiting),
            )
        };

        for listener in sessions.into_values() {
            listener.feed.close(Some(Error::Ended.to_string()));
        }

        // Dropping a sender tells the one who waits that the sidecar has ended.
        drop(waiting);
    }
}

/// The answer to a question. Dropped, it sends the one for when nobody answered.
#[derive(Default)]
pub(crate) struct Reply {
    asked: Option<(Sidecar, u64)>,
    otherwise: Value,
}

impl Reply {
    fn new(sidecar: &Sidecar, id: u64) -> Self {
        Self {
            asked: Some((sidecar.clone(), id)),
            otherwise: Value::Null,
        }
    }

    pub(crate) fn id(&self) -> u64 {
        self.asked.as_ref().map_or(0, |(_, id)| *id)
    }

    pub(crate) fn or(mut self, otherwise: Value) -> Self {
        self.otherwise = otherwise;
        self
    }

    pub(crate) fn send(mut self, answer: &Value) {
        if let Some((sidecar, id)) = self.asked.take() {
            sidecar.respond(id, answer);
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if let Some((sidecar, id)) = self.asked.take() {
            sidecar.respond(id, &self.otherwise);
        }
    }
}

/// A panic elsewhere does not spoil what is inside, every change here is a single step.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ends when the last `Sidecar` is dropped. That closes the input, and the sidecar ends too.
fn write(mut stdin: ChildStdin, lines: &Receiver<Vec<u8>>) {
    for line in lines {
        if stdin.write_all(&line).is_err() {
            return;
        }
    }
}

fn read(stdout: ChildStdout, mut child: Child, inner: &Weak<Inner>) {
    let mut lines = BufReader::with_capacity(64 * 1024, stdout);
    let mut line = Vec::new();

    // Reads to the end even when nobody listens, so the sidecar is never stuck on a full pipe.
    while let Ok(1..) = read_line(&mut lines, &mut line) {
        if let Some(inner) = inner.upgrade()
            && let Err(error) = Sidecar(inner).receive(&line)
        {
            eprintln!("The sidecar wrote what is not a message: {error}");
        }
    }

    if let Some(inner) = inner.upgrade() {
        inner.end();
    }

    if let Err(error) = child.wait() {
        tracing::warn!("the end of the sidecar was not waited for: {error}");
    }
}

fn read_line(lines: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<usize> {
    line.clear();
    lines.read_until(b'\n', line)
}

#[cfg(test)]
pub(crate) mod tests {
    use process::Environment;

    use std::{fs, path::Path};

    use futures::{StreamExt, channel::mpsc::unbounded, executor::block_on};

    use super::*;
    use crate::{Options, Session, program};

    /// A sidecar in shell. `$line` is the last request, the first one is already answered.
    pub(crate) fn script(then: &str) -> Command {
        let mut command = Environment::inherited().command("sh");
        let ready = json!({ "id": 1, "result": { "version": VERSION } });

        command
            .arg("-c")
            .arg(format!("read -r line; echo '{ready}'; {then}"));
        command
    }

    fn start(then: &str) -> Sidecar {
        block_on(Sidecar::start(script(then))).unwrap()
    }

    /// What a request gets after the sidecar wrote these lines.
    fn answer_after(lines: &[&str]) -> Result<Value> {
        let lines: Vec<_> =
            lines.iter().map(|line| format!("echo '{line}'")).collect();
        let sidecar =
            start(&format!("read -r line; {}; read -r line", lines.join("; ")));

        block_on(sidecar.request("ask", json!({})))
    }

    #[test]
    fn a_program_that_is_no_sidecar_is_an_error() {
        let start = |program: &str| {
            block_on(Sidecar::start(Environment::inherited().command(program))).err()
        };

        assert!(matches!(start("true"), Some(Error::Ended)));
        assert!(matches!(start("/no/such/program"), Some(Error::Start(_))));
    }

    #[test]
    fn another_version_of_the_protocol_is_an_error() {
        let mut command = Environment::inherited().command("sh");

        command.args(["-c", r#"read -r line; echo '{"id":1,"error":{"code":-32602,"message":"Version 2"}}'; read -r line"#]);

        let error = block_on(Sidecar::start(command)).err().unwrap();

        assert_eq!(error.to_string(), "Version 2");
    }

    #[test]
    fn another_version_of_the_sidecar_is_an_error() {
        let mut command = Environment::inherited().command("sh");

        command.args(["-c", r#"read -r line; echo '{"id":1,"result":{"version":"0.0.1"}}'; read -r line"#]);

        let error = block_on(Sidecar::start(command)).err().unwrap();

        assert_eq!(
            error.to_string(),
            format!(
                "the Claude Agent SDK is of version 0.0.1 and Aigent needs {VERSION}"
            )
        );
    }

    #[test]
    fn an_answer_may_be_a_value_nothing_or_an_error() {
        assert_eq!(
            answer_after(&[r#"{"id":2,"result":[1]}"#]).unwrap(),
            json!([1])
        );
        assert_eq!(
            answer_after(&[r#"{"id":2,"result":null}"#]).unwrap(),
            Value::Null
        );
        assert!(matches!(
            answer_after(&[r#"{"id":2,"error":{"code":1,"message":"no"}}"#]),
            Err(Error::Refused(message)) if message == "no"
        ));
    }

    #[test]
    fn what_makes_no_sense_is_skipped() {
        let answer = answer_after(&[
            "no JSON",
            "[]",
            "",
            r#"{"id":77,"result":"nobody waits"}"#,
            r#"{"id":null,"error":{"code":-32700,"message":"a wrong line"}}"#,
            r#"{"method":"news"}"#,
            r#"{"method":"session/message"}"#,
            r#"{"method":"session/message","params":{"session":"gone","message":{"type":"x"}}}"#,
            r#"{"method":"session/closed","params":{"session":"gone"}}"#,
            r#"{"id":2,"result":"fine"}"#,
        ]);

        assert_eq!(answer.unwrap(), "fine");
    }

    #[test]
    fn an_unknown_request_is_refused() {
        // Sends back the answer it got as the result.
        let sidecar = start(
            r#"read -r line; echo '{"id":9,"method":"new/thing"}'; read -r line; echo "{\"id\":2,\"result\":$line}"; read -r line"#,
        );
        let refusal: Value = block_on(sidecar.request("ask", json!({}))).unwrap();

        assert_eq!(
            (&refusal["id"], &refusal["error"]["code"]),
            (&json!(9), &json!(-32601))
        );
        assert_eq!(refusal["error"]["message"], "Unknown method: new/thing");
    }

    #[test]
    fn a_question_for_a_session_that_is_gone_is_denied() {
        let sidecar = start(
            r#"read -r line; echo '{"id":9,"method":"session/permission","params":{"session":"gone","toolName":"Bash","input":{}}}'; read -r line; echo "{\"id\":2,\"result\":$line}"; read -r line"#,
        );
        let answer: Value = block_on(sidecar.request("ask", json!({}))).unwrap();

        assert_eq!(answer["result"]["behavior"], "deny");
    }

    #[test]
    fn everyone_who_waits_learns_about_the_end() {
        let sidecar = start("read -r line");
        let (sender, mut events) = unbounded();

        sidecar.listen("a", Arc::new(Feed::new(None, sender)), &[]);
        assert!(matches!(
            block_on(sidecar.request::<Value>("ask", json!({}))),
            Err(Error::Ended)
        ));
        assert!(matches!(
            block_on(events.next()),
            Some(Event::Closed(Some(_)))
        ));
        assert!(block_on(events.next()).is_none());
        assert!(matches!(
            sidecar.post("late", &json!({}), None),
            Err(Error::Ended)
        ));
    }

    #[test]
    fn files_of_a_project_do_not_change_the_sidecar() {
        let project = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let stand_in = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../claude_agent/src/testing.ts");

        fs::write(project.path().join(".env"), "FROM_PROJECT=yes").unwrap();
        fs::write(
            project.path().join("bunfig.toml"),
            "preload = [\"./missing.ts\"]",
        )
        .unwrap();

        let mut command =
            Environment::inherited().command(program::sidecar().unwrap());

        command.current_dir(project.path());

        let mut options = Options {
            cwd: Some(elsewhere.path().to_owned()),
            setting_sources: Some(vec![]),
            ..Options::default()
        };

        options
            .other
            .insert("pathToClaudeCodeExecutable".to_owned(), json!(stand_in));

        block_on(async {
            let sidecar = Sidecar::start(command).await.unwrap();
            let (session, mut events, _) =
                Session::open(sidecar, options).await.unwrap();

            session.send("env FROM_PROJECT").await.unwrap();

            let Some(Event::Message(Message::Assistant(answer))) =
                events.next().await
            else {
                panic!("no answer")
            };

            assert_eq!(answer.text(), "undefined");
        });
    }
}
