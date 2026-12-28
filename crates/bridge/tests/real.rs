//! The types of the protocol against the bridge of Builders and what it has: it only reads.
//!
//! `AIGENT_BRIDGE=~/code/ade/builders cargo test -p bridge --test real -- --ignored --nocapture`

use std::{
    collections::BTreeMap,
    path::PathBuf,
    time::{Duration, Instant},
};

use bridge::{
    Client, Command, Event, Launch, Method, Notification, Program, Request, agent,
    workflow,
};
use crossbeam_channel::{Receiver, unbounded};
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(60);

struct Bridge {
    client: Client,
    events: Receiver<Event>,
    launch: Launch,
    last: u64,
}

impl Bridge {
    /// The result, what was told before it, and how long it took.
    fn ask<M: Method>(
        &mut self,
        params: &M,
    ) -> (M::Result, Vec<Notification>, Duration) {
        self.last += 1;
        let start = Instant::now();
        self.client.send(
            self.launch.clone(),
            Request::new(self.last, params).unwrap(),
        );
        let mut told = Vec::new();
        loop {
            match self.events.recv_timeout(TIMEOUT).expect(M::NAME) {
                Event::Response { id, result } => {
                    assert_eq!(id, self.last);
                    let value = result.unwrap_or_else(|err| {
                        panic!("{}: {err:?}", M::NAME);
                    });
                    let result = M::Result::deserialize(&value)
                        .unwrap_or_else(|err| panic!("{}: {err}", M::NAME));
                    return (result, told, start.elapsed());
                }
                Event::Notification(notification) => told.push(*notification),
                other => panic!("{other:?}"),
            }
        }
    }
}

#[test]
#[ignore = "needs Builders and what the user has there"]
fn the_threads_and_the_workflows_of_builders_are_understood() {
    // What the client does not understand is dropped with a warning.
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .try_init();
    let builders = PathBuf::from(
        std::env::var_os("AIGENT_BRIDGE").expect("AIGENT_BRIDGE, the folder"),
    );
    let (sender, events) = unbounded();
    let program = Program {
        name: "test".to_string(),
        version: "1.0".to_string(),
    };
    let client = Client::new(program, move |event| {
        let _ = sender.send(event);
    })
    .unwrap();
    let command = Command::new("bun").arg(
        builders
            .join("packages/bridge/src/main.ts")
            .display()
            .to_string(),
    );
    let mut bridge = Bridge {
        client,
        events,
        launch: Launch {
            command,
            workspace: builders.clone(),
        },
        last: 0,
    };

    let (profiles, _, took) = bridge.ask(&agent::Profiles {});
    println!("profiles: {} in {took:?}", profiles.profiles.len());

    let (list, _, took) = bridge.ask(&agent::Threads {
        cwd: builders.clone(),
        limit: Some(15),
        cursor: None,
    });
    println!("threads: {} in {took:?}", list.threads.len());
    for thread in &list.threads {
        // Without `start` the agent would run.
        let (opened, told, took) = bridge.ask(&agent::Load {
            cwd: builders.clone(),
            thread: thread.id.clone(),
            start: Some(false),
        });
        assert_eq!(opened.thread, thread.id);
        assert!(opened.options.is_none(), "the agent of a thread runs");
        let mut kinds = BTreeMap::new();
        for notification in &told {
            let kind = match notification {
                Notification::AgentUpdate(update) => format!("{:?}", update.update)
                    .split(['(', ' ', '{'])
                    .next()
                    .unwrap()
                    .to_string(),
                _ => "another".to_string(),
            };
            *kinds.entry(kind).or_insert(0) += 1;
        }
        println!("  {} updates in {took:?}: {kinds:?}", told.len());
        bridge.ask(&agent::Close {
            thread: thread.id.clone(),
        });
    }

    let (workflows, _, _) = bridge.ask(&workflow::List {});
    let (runs, _, took) = bridge.ask(&workflow::Runs {
        task: None,
        limit: Some(20),
        cursor: None,
    });
    println!(
        "workflows: {}, runs: {} in {took:?}",
        workflows.workflows.len(),
        runs.runs.len()
    );
    for run in &runs.runs {
        let (detail, _, _) = bridge.ask(&workflow::Show {
            run: run.id.clone(),
        });
        assert_eq!(&detail.run, run);
        bridge.ask(&workflow::Drafts {
            run: run.id.clone(),
        });
    }
}
