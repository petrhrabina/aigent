//! A fake bridge for tests (cargo feature `test-support`). It talks to no service.
//!
//! It answers each request with the result of its example in `fixtures/`, and one it has no
//! example for with "method not found". The parameter `thread` can make it do something else
//! first:
//!
//! | `thread` | Effect |
//! | --- | --- |
//! | `+notify` | sends each notification of the examples, and one no version knows |
//! | `+ask` | asks for a permission and answers the request with what came back |
//! | `+withdraw` | asks for a permission, takes it back and answers the request |
//! | `+exit:CODE` | exits with CODE instead of an answer |
//!
//! With the argument `--agent FILE` the service `agent` is not the examples but threads that
//! can be talked to, see [`script`]. `--workflow FOLDER` gives the service `workflow` a state,
//! see [`fake_workflow`](crate::fake_workflow).
//!
//! Other arguments: `--protocol N` is the version it says it speaks, `--exit CODE` makes it exit
//! when it is asked to initialize. The answer to `initialize` has the workspace it was given as
//! the version of the server. `--services A,B` are the services it offers instead of all.
//!
//! When its input ends it writes [`EXIT_MARKER_TEXT`] to the file named by the environment
//! variable [`EXIT_MARKER_ENV`], so that a test can tell it was asked to stop and not killed.

use std::{
    collections::BTreeMap,
    io::{BufRead, Stdin, stdin},
    path::Path,
    sync::Arc,
};

use serde_json::{Value, json};

pub(crate) mod output;
pub mod script;

use crate::fake_workflow::World;
use output::write;

/// Environment variable with the path of the file written when the input ends.
pub const EXIT_MARKER_ENV: &str = "FAKE_BRIDGE_EXIT_MARKER";
/// What is written to it.
pub const EXIT_MARKER_TEXT: &str = "stopped: input ended\n";

/// Runs the fake bridge over the standard streams. Returns the exit code.
pub fn run(args: impl IntoIterator<Item = String>) -> i32 {
    let fake = Fake::new(args);
    while let Some(message) = fake.read() {
        if let Some(agent) = &fake.agent
            && agent.take(&message)
        {
            continue;
        }
        if let Err(code) = fake.answer(&message) {
            return code;
        }
    }
    if let Some(marker) = std::env::var_os(EXIT_MARKER_ENV) {
        std::fs::write(marker, EXIT_MARKER_TEXT).expect("write the exit marker");
    }
    0
}

struct Fake {
    /// The examples by the names of their files.
    examples: BTreeMap<String, Value>,
    protocol: u32,
    exit: Option<i32>,
    agent: Option<Arc<script::Agent>>,
    services: Vec<String>,
    workflow: Option<World>,
    input: Stdin,
}

impl Fake {
    fn new(args: impl IntoIterator<Item = String>) -> Self {
        let mut fake = Self {
            examples: examples(),
            protocol: crate::PROTOCOL_VERSION,
            exit: None,
            agent: None,
            services: ["agent", "docs", "workflow"].map(str::to_string).into(),
            workflow: None,
            input: stdin(),
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let value = args.next().unwrap_or_default();
            match arg.as_str() {
                "--protocol" => fake.protocol = value.parse().expect("a version"),
                "--exit" => fake.exit = Some(value.parse().expect("a code")),
                "--agent" => {
                    fake.agent = Some(script::Agent::new(Path::new(&value)));
                }
                "--services" => {
                    fake.services = value.split(',').map(str::to_string).collect();
                }
                "--workflow" => {
                    fake.workflow = Some(World::new(value.into(), &fake.examples));
                }
                other => panic!("unknown argument {other}"),
            }
        }
        fake
    }

    /// The next message, `None` at the end of the input.
    fn read(&self) -> Option<Value> {
        let mut line = String::new();
        let read = self.input.lock().read_line(&mut line).expect("read");
        (read > 0).then(|| serde_json::from_str(&line).expect("a message"))
    }

    /// Answers a request; the error is the code to exit with.
    fn answer(&self, request: &Value) -> Result<(), i32> {
        let id = &request["id"];
        let method = request["method"].as_str().unwrap_or_default();
        if let Some(world) = &self.workflow
            && let Some(answer) = world.answer(method, &request["params"])
        {
            write(match answer {
                Ok(result) => json!({"id": id, "result": result}),
                Err(error) => json!({"id": id, "error": error}),
            });
            return Ok(());
        }
        let result = match request["params"]["thread"].as_str().unwrap_or_default() {
            _ if method == "initialize" => {
                if let Some(code) = self.exit {
                    return Err(code);
                }
                Some(json!({
                    "protocolVersion": self.protocol,
                    "server": {
                        "name": "Fake bridge",
                        "version": request["params"]["workspace"],
                    },
                    "services": self.services,
                }))
            }
            "+notify" => {
                self.notify();
                self.example(method)
            }
            "+ask" => {
                let ask = &self.examples["agent.permission.json"];
                write(json!({
                    "id": "ask", "method": ask["method"], "params": ask["params"],
                }));
                self.read()
            }
            "+withdraw" => {
                let ask = &self.examples["agent.permission.json"];
                write(json!({
                    "id": "back", "method": ask["method"], "params": ask["params"],
                }));
                write(json!({
                    "method": "$/cancelRequest", "params": {"id": "back"},
                }));
                self.example(method)
            }
            thread => match thread.strip_prefix("+exit:") {
                Some(code) => return Err(code.parse().expect("a code")),
                None => self.example(method),
            },
        };
        write(match result {
            Some(result) => json!({"id": id, "result": result}),
            None => json!({
                "id": id,
                "error": {"code": -32601, "message": format!("Method not found: {method}")},
            }),
        });
        Ok(())
    }

    /// The result of the example of `method`.
    fn example(&self, method: &str) -> Option<Value> {
        let example = self
            .examples
            .get(&format!("{}.json", method.replace('/', ".")))?;
        example.get("result").cloned()
    }

    fn notify(&self) {
        write(json!({"method": "agent/unheardOf", "params": {}}));
        for example in self.examples.values() {
            if example["kind"] == "notification" {
                write(json!({
                    "method": example["method"], "params": example["params"],
                }));
            }
        }
    }
}

/// The examples of the messages, by the names of their files in `fixtures/`.
pub fn examples() -> BTreeMap<String, Value> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    std::fs::read_dir(folder)
        .expect("the folder of the examples")
        .map(|entry| {
            let path = entry.expect("an example").path();
            let name = path.file_name().expect("a name").to_string_lossy();
            let text = std::fs::read_to_string(&path).expect("an example");
            let example = serde_json::from_str(&text)
                .unwrap_or_else(|err| panic!("{name}: {err}"));
            (name.into_owned(), example)
        })
        .collect()
}
