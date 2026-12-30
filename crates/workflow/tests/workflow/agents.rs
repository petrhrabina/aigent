//! Steps with an agent.

use std::{thread, time::Duration};

use claude_agent::Message;
use domain::{ErrorKind, RunId, State};
use pages::Template;
use record::Owner;
use serde_json::{Value, json};
use store::{RunRow, StepRow};
use workflow::Engine;

use crate::support::{World, conversation, shape, states, text, texts};

fn world() -> World {
    World::new(&[
        ("ticket", shape(&[("title", text())])),
        (
            "findings",
            shape(&[("title", text()), ("findings", texts())]),
        ),
    ])
}

/// A step whose agent does what the first word of `says` is for the stand-in.
fn agent(id: &str, says: &str, output: &str) -> Value {
    json!({ "id": id, "brick": "agent", "output": output,
        "settings": { "instructions": says, "model": "haiku" } })
}

fn after(mut step: Value, from: &str, input: &str) -> Value {
    step["from"] = json!([from]);
    step["input"] = json!(input);
    step
}

/// Waits until Claude has said something in the step.
fn wait_for_words(engine: &Engine, run: &RunId, step: &str) {
    for _ in 0..3000 {
        let messages = engine.said(run, step).unwrap();
        if messages
            .iter()
            .any(|it| matches!(it, Message::Assistant(_)))
        {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("the step {step} has said nothing");
}

#[test]
fn the_output_of_a_step_is_the_input_of_the_next() {
    let world = world();
    let engine = world.open();
    let found = r#"json {"title":"Crash","findings":["one"]}"#;
    let row = world.run(
        &engine,
        &json!([
            after(agent("analysis", found, "findings"), "ticket", "ticket"),
            agent("ticket", r#"json {"title":"Crash"}"#, "ticket"),
        ]),
    );
    assert_eq!(states(&row), [State::Done; 2], "{row:?}");
    assert_eq!(row.state, State::Done);
    // Each step is after those it waits for, whatever the order in the definition is.
    let names: Vec<_> = row.steps.iter().map(|it| it.step.as_str()).collect();
    assert_eq!(names, ["ticket", "analysis"]);
    let output = json!({ "title": "Crash", "findings": ["one"] });
    assert_eq!(row.steps[1].output, Some(output));
    assert!(row.steps.iter().all(|it| it.cost_usd > 0.0));

    let (asked, _) = conversation(&engine, &row.id, "analysis");
    assert!(asked.starts_with(found), "{asked}");
    assert!(asked.contains(r#""title": "Crash""#), "{asked}");
    let (first, _) = conversation(&engine, &row.id, "ticket");
    assert!(!first.contains("# Input"), "{first}");
}

#[test]
fn a_step_that_fails_says_why_and_what_it_cost() {
    let world = world();
    let engine = world.open();
    // What it does, a part of the reason, what must not be in it, and whether the price is known.
    for (says, reason, private, is_paid, has_output) in [
        (
            r#"json {"title":5150}"#,
            "The output does not fit the schema ticket: /title: ",
            "5150",
            true,
            true,
        ),
        (
            "echo walrus",
            "Claude has answered without the output",
            "walrus",
            true,
            false,
        ),
        (
            r#"raw {"type":"result","subtype":"error_max_budget_usd","total_cost_usd":1.5,"errors":[]}"#,
            "the most it may cost, 1 USD",
            "raw",
            true,
            false,
        ),
        ("crash now", "Claude has ended", "crash now", false, false),
    ] {
        let next = r#"json {"title":"a","findings":[]}"#;
        let row = world.run(
            &engine,
            &json!([
                agent("ticket", says, "ticket"),
                after(agent("next", next, "findings"), "ticket", "ticket"),
            ]),
        );
        assert_eq!(states(&row), [State::Failed, State::Waiting], "{row:?}");
        assert_eq!(row.state, State::Failed);
        let step = &row.steps[0];
        let error = step.error.as_deref().unwrap();
        assert!(error.contains(reason), "{says}: {error}");
        assert!(!error.contains(private), "{says}: {error}");
        assert_eq!(step.cost_usd > 0.0, is_paid, "{says}");
        assert_eq!(step.output.is_some(), has_output, "{says}");
    }
}

#[test]
fn agents_that_do_not_wait_for_each_other_run_together_until_a_stop() {
    let world = world();
    let engine = world.open();
    let definition = json!({ "name": "Test", "steps": [
        agent("a", "hold on", "ticket"),
        agent("b", "hold on", "ticket"),
        after(agent("c", "hold on", "ticket"), "a", "ticket"),
    ] });
    let workflow = world.save(&engine, &definition);
    let run = world.start(&engine, &workflow);
    // Both are in the middle of their answers at once.
    wait_for_words(&engine, &run, "a");
    wait_for_words(&engine, &run, "b");
    let row = world.store.run(&run).unwrap();
    assert_eq!(
        states(&row),
        [State::Running, State::Running, State::Waiting]
    );
    let again = world.start_with(&engine, &workflow, None).unwrap_err();
    assert_eq!(again.kind, ErrorKind::Refused, "it would be paid for twice");

    engine.stop(&run).unwrap();
    let row = world.end_of(&run);
    assert_eq!(row.state, State::Cancelled);
    assert_eq!(
        states(&row),
        [State::Cancelled, State::Cancelled, State::Waiting]
    );
    // What was done until the stop is paid for, and said.
    assert!(row.steps[..2].iter().all(|it| it.cost_usd > 0.0), "{row:?}");
    assert!(row.steps.iter().all(|it| it.error.is_none()));
}

#[test]
fn a_run_that_the_end_of_the_application_interrupted_says_so_and_does_not_go_on() {
    let world = world();
    let engine = world.open();
    let definition =
        json!({ "name": "Test", "steps": [agent("a", "hold on", "ticket")] });
    let workflow = world.save(&engine, &definition);
    let run = world.start(&engine, &workflow);
    wait_for_words(&engine, &run, "a");
    engine.end(Duration::from_secs(30));
    let interrupted = |row: &RunRow| {
        assert_eq!(
            (row.state, states(row)),
            (State::Failed, vec![State::Failed])
        );
        let error = row.steps[0].error.as_deref().unwrap();
        assert!(error.contains("Aigent has ended"), "{error}");
    };
    let row = world.store.run(&run).unwrap();
    interrupted(&row);
    assert!(row.steps[0].cost_usd > 0.0);
    assert!(world.start_with(&engine, &workflow, None).is_err());
    drop(engine);

    // One that was killed has written nothing about its end.
    let killed = RunRow {
        id: RunId::new("0d6a5b0e-6f0c-4b53-9c3e-6a4e1a0f7a11"),
        state: State::Running,
        ended: None,
        steps: vec![StepRow {
            state: State::Running,
            ended: None,
            error: None,
            ..row.steps[0].clone()
        }],
        ..row
    };
    world.store.add_run(&killed).unwrap();
    let asked = *world.asked.lock().unwrap();
    let engine = world.open();
    interrupted(&world.store.run(&killed.id).unwrap());
    let stopped = engine.stop(&killed.id).unwrap_err();
    assert_eq!(stopped.kind, ErrorKind::Refused);
    assert_eq!(*world.asked.lock().unwrap(), asked, "Claude was not asked");
}

#[test]
fn an_agent_has_only_what_its_step_says() {
    let world = world();
    let engine = world.open();
    let flag = |settings: Value, name: &str| {
        let mut step = agent("a", &format!("flag {name}"), "ticket");
        for (key, value) in settings.as_object().unwrap() {
            step["settings"][key] = value.clone();
        }
        let row = world.run(&engine, &json!([step]));
        conversation(&engine, &row.id, "a").1.concat()
    };
    for (name, expected) in [
        ("setting-sources", ""),
        ("tools", ""),
        ("permission-mode", "dontAsk"),
        ("model", "haiku"),
        ("max-turns", "30"),
        ("max-budget-usd", "1"),
    ] {
        assert_eq!(flag(json!({}), name), expected, "{name}");
    }
    let settings = json!({ "folder": true, "tools": ["Read", "Edit", "Write"],
        "max_cost_usd": 0.5 });
    let edit = format!("Edit(/{}/**)", world.cwd().display());
    assert_eq!(flag(settings.clone(), "allowedTools"), edit);
    assert_eq!(flag(settings.clone(), "tools"), "Read,Edit,Write");
    assert_eq!(flag(settings, "max-budget-usd"), "0.5");
}

#[test]
fn an_agent_reads_pages_as_they_are_now() {
    let world = world();
    let engine = world.open();
    let list = |id: &str, sql: &str| {
        format!(
            "<Section title=\"Title of {id}\" id=\"{id}\">\n<List query=\"{sql}\"/>\n</Section>"
        )
    };
    let known = list("known", "select name from workspaces");
    let empty = list("empty", "select 1 where 0");
    let wrong = list("wrong", "select 1 from nowhere");
    world.page("about", &format!("{known}\n\n{empty}\n\n{wrong}"));
    let run = |context: Value| {
        let mut step = agent("a", "echo", "ticket");
        step["settings"]["context"] = context;
        world.run(&engine, &json!([step]))
    };

    let row = run(json!([
        { "page": "about.mdx", "section": "known" },
        { "page": "about.mdx", "section": "empty" }
    ]));
    let (asked, _) = conversation(&engine, &row.id, "a");
    assert!(asked.contains("## Title of known\n\n- app"), "{asked}");
    assert!(asked.contains("_Nothing is known here yet._"), "{asked}");
    assert!(!asked.contains("nowhere"), "{asked}");

    // A page that is wrong would be paid for in vain.
    let asked = *world.asked.lock().unwrap();
    let row = run(json!([{ "page": "about.mdx" }]));
    let error = row.steps[0].error.as_deref().unwrap();
    assert!(
        error.contains("The page about.mdx has a mistake"),
        "{error}"
    );
    assert_eq!(*world.asked.lock().unwrap(), asked);
}

#[test]
fn an_output_is_a_record_that_a_page_shows() {
    let world = world();
    let engine = world.open();
    let template = Template::parse(
        "tickets",
        r#"<Table query="select title, r.name as run from ticket
           join runs r on r.workspace = ticket.workspace
           where ticket.workspace = :workspace"/>"#,
    );
    let markdown = || {
        let owner = Owner {
            project: None,
            ..world.owner.clone()
        };
        let mut queries = world.records().queries(owner).unwrap();
        pages::markdown(&template.evaluate(&mut queries).0)
    };
    let mut step = agent("ticket", r#"json {"title":"Crash"}"#, "ticket");
    step["record"] = json!({ "key": "title" });
    let row = world.run(&engine, &json!([step]));
    assert_eq!(row.state, State::Done, "{row:?}");
    let expected = "# tickets\n\n| title | run |\n| --- | --- |\n| Crash | Test |\n";
    assert_eq!(markdown(), expected);
    // The same key is the same record, there are only more runs of it.
    world.run(&engine, &json!([step]));
    let mut queries = world.records().queries(world.owner.clone()).unwrap();
    let count = queries.rows("select count(*) from ticket", 1).unwrap();
    assert_eq!(count.rows[0][0].to_string(), "1");
}

#[test]
fn a_line_that_broke_off_does_not_hide_the_others() {
    let world = world();
    let engine = world.open();
    let row = world.run(&engine, &json!([agent("a", "echo hello", "ticket")]));
    let path = world.root().join(format!("runs/{}/a.jsonl", row.id));
    let whole = fs::read_to_string(&path).unwrap();
    assert!(whole.lines().all(|it| it.contains("\"timestamp\":")));
    let before = engine.said(&row.id, "a").unwrap();
    assert!(matches!(before.last(), Some(Message::Result(_))));
    fs::write(&path, format!("{whole}{{\"type\":\"assist")).unwrap();
    assert_eq!(engine.said(&row.id, "a").unwrap(), before);
    // A step that has said nothing, or whose file was cleaned.
    assert_eq!(engine.said(&row.id, "b").unwrap(), []);
}
