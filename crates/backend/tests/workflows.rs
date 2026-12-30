//! Workflows by the calls of the window, with Claude Code played by `StandInClaude`. How steps go is
//! tested in the crate `workflow`.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[path = "support/stand_in.rs"]
mod stand_in;

use std::thread;
use std::time::{Duration, Instant};

use backend::LocalBackend;
use domain::{
    Backend, BackendEvent, ErrorKind, Feature, NewProject, NewRun, ProjectId, RunId,
    State, Tokens, Tool, WorkflowId, WorkspaceId, WorktreeId,
};
use futures::channel::mpsc::UnboundedReceiver;
use paths::Directory;
use serde_json::{Value, json};
use stand_in::StandIn;
use store::Store;
use workspace::Store as _;

const LIMIT: Duration = Duration::from_secs(60);

struct Test {
    _folder: tempfile::TempDir,
    backend: LocalBackend,
    workspace: WorkspaceId,
    project: ProjectId,
    events: UnboundedReceiver<BackendEvent>,
}

fn open() -> Test {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    Directory::set_home(&root.join("home")).unwrap();
    let schema = json!({ "type": "object", "properties": { "title": { "type": "string" } },
        "required": ["title"] });
    let schemas = Directory::schema_directory().unwrap();
    fs::write(schemas.join("ticket.json"), schema.to_string()).unwrap();
    fs::create_dir(root.join("app")).unwrap();
    let store = Store::open(&Directory::database_path().unwrap()).unwrap();
    let claude = StandIn::new(root.join("bin"));
    let backend = LocalBackend::new(store)
        .with_claude(claude.settings(&root.join("claude")))
        .unwrap()
        .with_workflows()
        .unwrap();
    let workspace = backend.workspaces().add(&root.join("app")).unwrap().id;
    let project = NewProject {
        workspace: workspace.clone(),
        name: "Returns".into(),
        description: String::new(),
    };
    let project = backend.create_project(&project).unwrap().id;
    Test {
        events: backend.events(),
        _folder: folder,
        backend,
        workspace,
        project,
    }
}

fn agent(says: &str) -> Value {
    json!({ "name": "Research", "description": "Reads a ticket", "steps": [{
        "id": "ticket", "brick": "agent", "output": "ticket",
        "settings": { "instructions": says, "model": "haiku", "effort": "low" }
    }] })
}

impl Test {
    fn save(&self, definition: &Value) -> WorkflowId {
        let saved =
            self.backend
                .save_workflow(&self.workspace, None, None, definition);
        saved.unwrap()
    }

    fn start(&self, workflow: &WorkflowId) -> RunId {
        self.backend.start_run(&self.new_run(workflow)).unwrap()
    }

    fn new_run(&self, workflow: &WorkflowId) -> NewRun {
        NewRun {
            workflow: workflow.clone(),
            project: self.project.clone(),
            worktree: None,
            input: None,
            max_cost_usd: 1.0,
        }
    }

    fn wait(
        &self,
        run: &RunId,
        is_there: impl Fn(&domain::Run) -> bool,
    ) -> domain::Run {
        let started = Instant::now();
        loop {
            let found = self.backend.run(run).unwrap();
            if is_there(&found) {
                return found;
            }
            assert!(started.elapsed() < LIMIT, "{found:?}");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn a_workflow_is_saved_run_and_archived() {
    let mut test = open();
    let backend = &test.backend;
    assert!(backend.offers(Feature::Workflows));
    let bricks = backend.bricks().unwrap();
    let bricks: Vec<_> = bricks
        .iter()
        .map(|it| (it.name.as_str(), it.is_paid))
        .collect();
    assert_eq!(bricks, [("agent", true), ("fetch", false)]);

    let mut definition = agent(r#"json {"title":"Crash"}"#);
    definition["steps"][0]["output"] = json!("nothing");
    let check =
        |it: &Value| backend.check_workflow(&test.workspace, None, it).unwrap();
    let problem = check(&definition).remove(0);
    let told = "The step ticket: output: there is no schema nothing";
    assert_eq!(problem.to_string(), told);
    let refused = backend.save_workflow(&test.workspace, None, None, &definition);
    let refused = refused.unwrap_err();
    assert_eq!(refused.kind, ErrorKind::Refused);
    assert!(refused.message.contains(told), "{refused}");

    definition["steps"][0]["output"] = json!("ticket");
    let id = test.save(&definition);
    let listed = backend.workflows(&test.workspace).unwrap();
    assert_eq!(listed.problems, []);
    let workflow = &listed.items[0];
    assert_eq!((&workflow.id, workflow.name.as_str()), (&id, "Research"));
    assert_eq!(workflow.result, "ticket");
    let step = &workflow.steps[0];
    let known = (&step.agents[0].model[..], &step.agents[0].effort[..]);
    assert_eq!(known, ("haiku", "low"));
    assert_eq!(workflow.max_cost_usd(), 1.0);
    let kept = backend.workflow_definition(&id).unwrap();
    assert_eq!(
        kept["steps"][0]["settings"],
        definition["steps"][0]["settings"]
    );

    let in_worktree = NewRun {
        worktree: Some(WorktreeId::new("w")),
        ..test.new_run(&id)
    };
    let error = backend.start_run(&in_worktree).unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotFound);
    let run = test.start(&id);
    let ended = test.wait(&run, |it| it.state != State::Running);
    assert_eq!((ended.state, ended.failure()), (State::Done, None));
    assert_eq!(ended.steps[0].output, Some(json!({ "title": "Crash" })));
    assert!(ended.cost_usd() > 0.0 && ended.steps[0].calls[0].is_done);
    let runs = backend.runs(&test.workspace).unwrap().items;
    assert_eq!((runs.len(), runs[0].cost_usd()), (1, ended.cost_usd()));
    let told = BackendEvent::RunChanged {
        workspace: test.workspace.clone(),
        run: run.clone(),
    };
    assert_eq!(test.events.try_recv().unwrap(), told);
    let of_run = |it: BackendEvent| match it {
        BackendEvent::RunEnded { run, .. } => Some(run),
        _ => None,
    };
    // It comes from the thread of the run, a while after the state is written.
    let started = Instant::now();
    let told = loop {
        match test.events.try_recv() {
            Ok(event) => {
                if let Some(run) = of_run(event) {
                    break run;
                }
            }
            Err(_) => thread::sleep(Duration::from_millis(5)),
        }
        assert!(started.elapsed() < LIMIT, "the end was not told");
    };
    assert_eq!(told, run);
    assert!(test.events.try_recv().is_err(), "nothing comes after it");
    let prompt = ended.steps[0].calls[0].prompt.as_deref().unwrap();
    assert!(prompt.starts_with("json "), "{prompt}");

    backend.archive_run(&run).unwrap();
    assert!(backend.runs(&test.workspace).unwrap().items[0].archived);
    backend.remove_workflow(&id).unwrap();
    assert_eq!(
        backend.workflows(&test.workspace).unwrap().items,
        [] as [std::sync::Arc<domain::Workflow>; 0]
    );
    assert_eq!(backend.run(&run).unwrap().workflow.name, "Research");
}

#[test]
fn the_end_of_the_application_ends_its_runs() {
    let test = open();
    let run = test.start(&test.save(&agent("hold on")));
    test.wait(&run, |it| it.steps[0].state == State::Running);
    let busy = test.backend.busy_runs();
    assert_eq!((busy.len(), busy[0].name.as_str()), (1, "Research"));
    assert_eq!((&busy[0].run, &busy[0].workspace), (&run, &test.workspace));
    test.backend.end();
    assert_eq!(test.backend.busy_runs(), []);
    let ended = test.backend.run(&run).unwrap();
    let (step, why) = ended.failure().unwrap();
    assert_eq!((ended.state, step.name.as_str()), (State::Failed, "ticket"));
    assert!(why.contains("Aigent has ended"), "{why}");
}

/// The file of a step as Claude Code would fill it.
#[test]
fn the_detail_of_an_agent_is_read_from_what_was_said() {
    let test = open();
    let run = test.start(&test.save(&agent(r#"json {"title":"Crash"}"#)));
    let ended = test.wait(&run, |it| it.state != State::Running);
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
    let path = Directory::runs_directory().unwrap();
    let path = path.join(format!("{run}/ticket.jsonl"));
    let write = |lines: &[Value]| {
        let lines: Vec<_> = lines.iter().map(|it| format!("{it}\n")).collect();
        fs::write(&path, lines.concat()).unwrap();
    };
    write(&lines);
    let read = test.backend.run(&run).unwrap();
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
    let read = test.backend.run(&run).unwrap();
    let spent = Tokens {
        input: 101,
        output: 7,
        cached: 0,
    };
    assert_eq!(read.steps[0].calls[0].tokens, spent);
    // The list does not read files.
    let listed = test.backend.runs(&test.workspace).unwrap().items.remove(0);
    assert_eq!(listed.steps[0].calls[0].tools, [] as [domain::ToolCall; 0]);
}

#[test]
fn without_a_claude_and_a_home_nothing_of_it_is_offered() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(&folder.path().join("aigent.db")).unwrap();
    let backend = LocalBackend::new(store);
    assert!(!backend.offers(Feature::Workflows));
    let error = backend.bricks().unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotOffered);
}
