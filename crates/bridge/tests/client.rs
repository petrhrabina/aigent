//! The client with the fake bridge: the start, the end and what is between.

use std::{path::PathBuf, time::Duration};

use bridge::{
    Ask, Client, Command, Event, Initialize, Initialized, Launch, Method,
    Notification, PROTOCOL_VERSION, Program, Request, RpcError, agent, docs,
    fake_bridge,
};
use crossbeam_channel::{Receiver, unbounded};
use serde::Deserialize;
use serde_json::json;

const TIMEOUT: Duration = Duration::from_secs(30);

struct Bridge {
    client: Client,
    events: Receiver<Event>,
    launch: Launch,
}

fn program() -> Program {
    Program {
        name: "test".to_string(),
        version: "1.0".to_string(),
    }
}

/// The fake bridge with `args`, not started yet.
fn fake(args: &[&str]) -> Bridge {
    let (sender, events) = unbounded();
    let client = Client::new(program(), move |event| {
        // A test that is over does not listen.
        let _ = sender.send(event);
    })
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_fake_bridge"));
    command.args = args.iter().map(|arg| arg.to_string()).collect();
    Bridge {
        client,
        events,
        launch: Launch {
            command,
            workspace: PathBuf::from("/work"),
        },
    }
}

impl Bridge {
    fn send<M: Method>(&self, id: u64, params: &M) {
        let request = Request::new(id, params).unwrap();
        self.client.send(self.launch.clone(), request);
    }

    fn next(&self) -> Event {
        self.events.recv_timeout(TIMEOUT).expect("an event")
    }

    /// The next event, which answers the request `id`.
    fn answer<M: Method>(&self, id: u64) -> Result<M::Result, RpcError> {
        match self.next() {
            Event::Response { id: of, result } => {
                assert_eq!(of, id);
                result.map(|value| M::Result::deserialize(&value).unwrap())
            }
            other => panic!("{other:?}"),
        }
    }

    fn profiles(&self, id: u64) {
        self.send(id, &agent::Profiles {});
        let profiles = self.answer::<agent::Profiles>(id).unwrap();
        assert_eq!(profiles.default, "personal");
    }
}

fn thread(id: &str) -> agent::Close {
    agent::Close { thread: id.into() }
}

#[test]
fn the_first_request_starts_the_bridge_and_introduces_aigent() {
    let bridge = fake(&[]);
    let hello = Initialize {
        protocol_version: PROTOCOL_VERSION,
        client: program(),
        workspace: PathBuf::from("/ignored"),
    };
    // Both wait for the start.
    bridge.send(7, &hello);
    bridge.send(8, &docs::Pages {});
    let info: Initialized = bridge.answer::<Initialize>(7).unwrap();
    assert_eq!(info.server.name, "Fake bridge");
    assert_eq!(info.server.version, "/work", "the workspace it was given");
    assert_eq!(info.services, ["agent", "docs", "workflow"]);
    let pages = bridge.answer::<docs::Pages>(8).unwrap();
    assert_eq!(pages.pages.len(), 2);
}

#[test]
fn what_the_bridge_tells_comes_before_the_answer_it_told_it_before() {
    let bridge = fake(&[]);
    bridge.send(1, &thread("+notify"));
    let mut told = Vec::new();
    loop {
        match bridge.next() {
            Event::Notification(notification) => told.push(*notification),
            Event::Response { id: 1, result } => {
                result.unwrap();
                break;
            }
            other => panic!("{other:?}"),
        }
    }
    let of = |wanted: fn(&Notification) -> bool| {
        told.iter()
            .filter(|notification| wanted(notification))
            .count()
    };
    assert!(of(|n| matches!(n, Notification::AgentUpdate(_))) > 5);
    assert_eq!(of(|n| matches!(n, Notification::AgentStatus(_))), 1);
    assert_eq!(of(|n| matches!(n, Notification::AgentOptions(_))), 1);
    assert_eq!(of(|n| matches!(n, Notification::DocsChanged(_))), 1);
    assert_eq!(of(|n| matches!(n, Notification::WorkflowChanged(_))), 1);
}

#[test]
fn a_request_of_the_bridge_is_answered_and_an_error_of_it_is_passed_on() {
    let bridge = fake(&[]);
    // The fake answers with the answer it got.
    let request = Request::new(1, &thread("+ask")).unwrap();
    bridge.client.send(bridge.launch.clone(), request);
    let Event::Asked { id, question } = bridge.next() else {
        panic!("a question");
    };
    let Ask::Permission(permission) = question else {
        panic!("a permission");
    };
    assert_eq!(permission.options.len(), 3);
    let outcome = json!({"outcome": "selected", "optionId": "reject"});
    bridge.client.answer(id, Ok(outcome.clone()));
    // Answered already, so this one goes nowhere.
    bridge
        .client
        .answer(id, Ok(json!({"outcome": "cancelled"})));
    let Event::Response { result, .. } = bridge.next() else {
        panic!("an answer");
    };
    let got = result.unwrap();
    assert_eq!(got["id"], "ask");
    assert_eq!(got["result"], outcome);

    let request = Request {
        id: 2,
        method: "agent/unheardOf".to_string(),
        params: json!({}),
    };
    bridge.client.send(bridge.launch.clone(), request);
    let Event::Response { id: 2, result } = bridge.next() else {
        panic!("an answer");
    };
    assert_eq!(result.unwrap_err().code, RpcError::METHOD_NOT_FOUND);
}

#[test]
fn a_request_the_bridge_takes_back_is_withdrawn() {
    let bridge = fake(&[]);
    bridge.send(1, &thread("+withdraw"));
    let Event::Asked { id, .. } = bridge.next() else {
        panic!("a question");
    };
    assert_eq!(bridge.next(), Event::Withdrawn { id });
    bridge.answer::<agent::Close>(1).unwrap();
    // It is too late, which does no harm.
    bridge
        .client
        .answer(id, Ok(json!({"outcome": "cancelled"})));
    bridge.profiles(2);
}

/// Sends `text` to the thread and gathers what comes until the turn ends. A question is given
/// `answers` in turn.
fn turn(bridge: &Bridge, id: u64, thread: &str, text: &str) -> Vec<Event> {
    bridge.send(
        id,
        &agent::Prompt {
            thread: thread.into(),
            content: vec![bridge::session::ContentBlock::text(text)],
        },
    );
    let mut events = Vec::new();
    loop {
        let event = bridge.next();
        if let Event::Asked { id, question } = &event {
            let answer = match question {
                Ask::Permission(_) => {
                    json!({"outcome": "selected", "optionId": "allow"})
                }
                Ask::Question(_) => json!({"answers": {"Which currency?": "CZK"}}),
            };
            bridge.client.answer(*id, Ok(answer));
        }
        let done = matches!(&event, Event::Response { id: of, .. } if *of == id);
        events.push(event);
        if done {
            return events;
        }
    }
}

#[test]
fn a_scripted_thread_is_talked_to_and_kept_for_the_next_bridge() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("threads.json");
    let args = ["--agent", file.to_str().unwrap()];
    let new = agent::New {
        cwd: PathBuf::from("/work"),
        profile: None,
        model: Some("haiku".to_string()),
        effort: None,
        mode: None,
    };
    let bridge = fake(&args);
    bridge.send(1, &new);
    let opened = bridge.answer::<agent::New>(1).unwrap();
    assert_eq!(opened.options.unwrap().model, "haiku");
    let id = opened.thread.as_str().to_string();
    let events = turn(&bridge, 2, &id, "+tool +permission +question");
    let asked = events
        .iter()
        .filter(|event| matches!(event, Event::Asked { .. }))
        .count();
    assert_eq!(asked, 2);
    let said = format!("{events:?}");
    assert!(said.contains("answer: allow"), "{said}");
    assert!(said.contains("CZK"), "{said}");
    drop(bridge);

    let bridge = fake(&args);
    bridge.send(
        1,
        &agent::Load {
            cwd: PathBuf::from("/work"),
            thread: opened.thread.clone(),
            start: Some(false),
        },
    );
    let mut history = 0;
    let loaded = loop {
        match bridge.next() {
            Event::Notification(_) => history += 1,
            Event::Response { result, .. } => break result.unwrap(),
            other => panic!("{other:?}"),
        }
    };
    assert!(history > 5, "{history}");
    assert_eq!(loaded.get("options"), None, "its agent was not started");
    let events = turn(&bridge, 2, &id, "hello");
    let told = events.iter().any(|event| {
        matches!(event, Event::Notification(told)
            if matches!(**told, Notification::AgentOptions(_)))
    });
    assert!(told, "the options are told when the agent starts");
}

#[test]
fn a_bridge_of_another_version_is_refused_and_stopped() {
    let bridge = fake(&["--protocol", "2"]);
    for id in [1, 2] {
        // The second one is asked again, in case it is another bridge by now.
        bridge.send(id, &agent::Profiles {});
        let err = bridge.answer::<agent::Profiles>(id).unwrap_err();
        assert_eq!(
            err.message,
            "the bridge speaks version 2 of the protocol, Aigent needs version 1"
        );
    }
}

#[test]
fn a_bridge_that_ends_is_told_and_started_again_by_the_next_request() {
    let bridge = fake(&[]);
    bridge.profiles(1);
    bridge.send(2, &thread("+exit:3"));
    let err = bridge.answer::<agent::Close>(2).unwrap_err();
    assert!(err.is_connection_closed(), "{err}");
    // It may not be told yet that it ended: the request waits for the next bridge.
    bridge.send(3, &agent::Profiles {});
    assert_eq!(
        bridge.next(),
        Event::Exited {
            message: "The bridge ended unexpectedly (exit code 3)".to_string()
        }
    );
    bridge.answer::<agent::Profiles>(3).unwrap();
    bridge.profiles(4);
}

#[test]
fn a_bridge_that_ends_as_it_starts_refuses_the_requests() {
    let bridge = fake(&["--exit", "4"]);
    bridge.send(1, &agent::Profiles {});
    let err = bridge.answer::<agent::Profiles>(1).unwrap_err();
    assert_eq!(err.message, "the bridge ended as it started (exit code 4)");
}

#[test]
fn a_program_that_is_not_there_refuses_the_request() {
    let mut bridge = fake(&[]);
    bridge.launch.command = Command::new("no-such-bridge-program-xyz");
    bridge.send(1, &agent::Profiles {});
    let err = bridge.answer::<agent::Profiles>(1).unwrap_err();
    assert!(
        err.message
            .starts_with("could not start the bridge `no-such-bridge-program-xyz`"),
        "{err}"
    );
}

#[test]
fn dropping_the_client_asks_the_bridge_to_stop() {
    let folder = tempfile::tempdir().unwrap();
    let marker = folder.path().join("stopped");
    let mut bridge = fake(&[]);
    bridge.launch.command.env.push((
        fake_bridge::EXIT_MARKER_ENV.to_string(),
        marker.display().to_string(),
    ));
    bridge.profiles(1);
    let Bridge { client, events, .. } = bridge;
    drop(client);
    // The end that was asked for is no event; the sender goes with the last thread.
    assert!(events.recv_timeout(TIMEOUT).is_err());
    assert_eq!(
        std::fs::read_to_string(marker).unwrap(),
        fake_bridge::EXIT_MARKER_TEXT
    );
}
