//! What the window asks of the engine, from a new workflow to the detail of an agent.

use std::thread;
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedReceiver;
use serde_json::{Value, json};
use workflow::{
    Engine as _, Error, NewRun, News, RunId, State, Tokens, Tool, ToolCall,
    WorkflowId,
};
use worktree::WorktreeId;

use crate::support::{World, end_of, shape, text, wait};

const LIMIT: Duration = Duration::from_secs(60);

fn world() -> World {
    World::new(&[("ticket", shape(&[("title", text())]))])
}

fn agent(says: &str) -> Value {
    json!({ "name": "Research", "description": "Reads a ticket", "steps": [{
        "id": "ticket", "brick": "agent", "output": "ticket",
        "settings": { "instructions": says, "model": "haiku", "effort": "low" }
    }] })
}

fn new_run(world: &World, workflow: &WorkflowId) -> NewRun {
    NewRun {
        workflow: workflow.clone(),
        project: world.project(),
        worktree: None,
        input: None,
        max_cost_usd: 1.0,
    }
}

/// Waits for the end of the run, which comes from its thread a while after the state is written.
fn told_end(news: &mut UnboundedReceiver<News>) -> RunId {
    let started = Instant::now();
    loop {
        match news.try_recv() {
            Ok(News::Ended { run, .. }) => return run,
            Ok(News::Run { .. }) => {}
            Err(_) => thread::sleep(Duration::from_millis(5)),
        }
        assert!(started.elapsed() < LIMIT, "the end was not told");
    }
}

#[test]
fn a_workflow_is_saved_run_and_archived() {
    let world = world();
    let engine = world.open();
    let mut news = engine.changed();
    let workspace = &world.owner.workspace;
    let bricks = engine.bricks();
    let bricks: Vec<_> = bricks
        .iter()
        .map(|it| (it.name.as_str(), it.is_paid))
        .collect();
    assert_eq!(bricks, [("agent", true), ("fetch", false)]);

    let mut definition = agent(r#"json {"title":"Crash"}"#);
    definition["steps"][0]["output"] = json!("nothing");
    let problem = engine.check(&world.owner, &definition).unwrap().remove(0);
    let told = "The step ticket: output: there is no schema nothing";
    assert_eq!(problem.to_string(), told);
    let refused = engine.save(&world.owner, None, &definition).unwrap_err();
    assert!(matches!(refused, Error::CannotRun(_)), "{refused}");
    assert!(refused.to_string().contains(told), "{refused}");

    definition["steps"][0]["output"] = json!("ticket");
    let id = world.save(&engine, &definition);
    let listed = engine.workflows(workspace).unwrap();
    assert!(listed.problems.is_empty(), "{:?}", listed.problems);
    let workflow = &listed.items[0];
    assert_eq!((&workflow.id, workflow.name.as_str()), (&id, "Research"));
    assert_eq!(workflow.result, "ticket");
    let step = &workflow.steps[0];
    let known = (&step.agents[0].model[..], &step.agents[0].effort[..]);
    assert_eq!(known, ("haiku", "low"));
    assert_eq!(workflow.max_cost_usd(), 1.0);
    let kept = engine.definition(&id).unwrap();
    assert_eq!(
        kept["steps"][0]["settings"],
        definition["steps"][0]["settings"]
    );

    let in_worktree = NewRun {
        worktree: Some(WorktreeId::new("w")),
        ..new_run(&world, &id)
    };
    let error = engine.start(&in_worktree).unwrap_err();
    let is_unknown = matches!(error, Error::Worktree(worktree::Error::Unknown(_)));
    assert!(is_unknown, "{error}");
    let run = world.start(&engine, &id);
    let ended = end_of(&engine, &run);
    assert_eq!((ended.state, ended.failure()), (State::Done, None));
    assert_eq!(ended.steps[0].output, Some(json!({ "title": "Crash" })));
    assert!(ended.cost_usd() > 0.0 && ended.steps[0].calls[0].is_done);
    let runs = engine.runs(workspace).unwrap().items;
    assert_eq!((runs.len(), runs[0].cost_usd()), (1, ended.cost_usd()));
    let changed = News::Run {
        workspace: workspace.clone(),
    };
    assert_eq!(news.try_recv().unwrap(), changed);
    assert_eq!(told_end(&mut news), run);
    assert!(news.try_recv().is_err(), "nothing comes after it");
    let prompt = ended.steps[0].calls[0].prompt.as_deref().unwrap();
    assert!(prompt.starts_with("json "), "{prompt}");

    engine.archive(&run).unwrap();
    assert!(engine.runs(workspace).unwrap().items[0].archived);
    engine.remove(&id).unwrap();
    assert_eq!(
        engine.workflows(workspace).unwrap().items,
        [] as [std::sync::Arc<workflow::Workflow>; 0]
    );
    assert_eq!(engine.run(&run).unwrap().workflow.name, "Research");
}

#[test]
fn the_end_of_the_application_ends_its_runs() {
    let world = world();
    let engine = world.open();
    let run = world.start(&engine, &world.save(&engine, &agent("hold on")));
    wait(&engine, &run, |it| it.steps[0].state == State::Running);
    let busy = engine.busy();
    assert_eq!((busy.len(), busy[0].name.as_str()), (1, "Research"));
    let known = (&busy[0].run, &busy[0].workspace);
    assert_eq!(known, (&run, &world.owner.workspace));
    engine.end();
    assert_eq!(engine.busy(), []);
    let ended = engine.run(&run).unwrap();
    let (step, why) = ended.failure().unwrap();
    assert_eq!((ended.state, step.name.as_str()), (State::Failed, "ticket"));
    assert!(why.contains("Aigent has ended"), "{why}");
}

/// The file of a step as Claude Code would fill it.
#[test]
fn the_detail_of_an_agent_is_read_from_what_was_said() {
    let world = world();
    let engine = world.open();
    let run = world.start(
        &engine,
        &world.save(&engine, &agent(r#"json {"title":"Crash"}"#)),
    );
    let ended = wait(&engine, &run, |it| it.state != State::Running);
    let at = |milliseconds: u64| {
        let time = ended.started + Duration::from_millis(milliseconds);
        jiff::Timestamp::try_from(time).unwrap().to_string()
    };
    let call = |id: &str, name: &str, input: Value, time: u64| {
        json!({ "type": "assistant", "uuid": id, "timestamp": at(time), "message": {
            "id": id, "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }],
            "usage": { "input_tokens": 10, "output_tokens": 2, "cache_read_input_tokens": 5 }
        } })
    };
    let result = |id: &str, text: &str, is_error: bool, time: u64| {
        json!({ "type": "user", "uuid": format!("{id}-end"), "timestamp": at(time), "message": {
            "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id,
                "content": text, "is_error": is_error }]
        } })
    };
    let mut lines = vec![
        call("one", "Read", json!({ "file_path": "/app/a.rs" }), 100),
        result("one", "text", false, 350),
        call(
            "two",
            "WebFetch",
            json!({ "url": "https://example.com" }),
            400,
        ),
        result("two", "refused", true, 500),
    ];
    let path = world.root().join(format!("runs/{run}/ticket.jsonl"));
    let write = |lines: &[Value]| {
        let lines: Vec<_> = lines.iter().map(|it| format!("{it}\n")).collect();
        fs::write(&path, lines.concat()).unwrap();
    };
    write(&lines);
    let read = engine.run(&run).unwrap();
    let agent = &read.steps[0].calls[0];
    // Of a step that was cut off, the answers are added up.
    let spent = Tokens {
        input: 20,
        output: 4,
        cached: 10,
    };
    assert_eq!(agent.tokens, spent);
    let [first, second] = &agent.tools[..] else {
        panic!("{:?}", agent.tools);
    };
    assert_eq!(
        (first.tool, first.input.as_str()),
        (Tool::Read, "/app/a.rs")
    );
    let length = first.elapsed.as_millis();
    assert!((249..=251).contains(&length), "{length}");
    assert!((99..=101).contains(&first.start.as_millis()));
    assert_eq!(second.tool, Tool::Other);
    assert_eq!(second.input, "WebFetch https://example.com");
    assert!(second.is_error && !first.is_error);

    lines.push(json!({ "type": "result", "subtype": "success",
        "usage": { "input_tokens": 100, "output_tokens": 7, "cache_creation_input_tokens": 1 } }));
    write(&lines);
    let read = engine.run(&run).unwrap();
    let spent = Tokens {
        input: 101,
        output: 7,
        cached: 0,
    };
    assert_eq!(read.steps[0].calls[0].tokens, spent);
    // The list does not read files.
    let listed = engine.runs(&world.owner.workspace).unwrap().items.remove(0);
    assert_eq!(listed.steps[0].calls[0].tools, [] as [ToolCall; 0]);
}
