//! Pages that a run is given at its start, and those in the context of its steps.

use project::Store as _;
use record::Record;
use serde_json::{Value, json};
use workflow::{Engine as _, Error, LocalEngine, State, WorkflowId};

use crate::support::{World, conversation, end_of, shape, start_with, text, wait};

const PRICES: &str =
    "<List query=\"select name from price where workspace = :workspace\"/>";
const ABOUT: &str =
    "<List query=\"select description from projects where id = :project\"/>";

fn page() -> Value {
    json!({ "type": "string", "format": "page" })
}

/// A workspace with two projects, a page of its own and one of each project.
fn world() -> World {
    let mut asked = shape(&[("page", page()), ("note", text())]);
    asked["required"] = json!(["page"]);
    let world = World::new(&[
        ("asked", asked),
        ("read", shape(&[("page", text())])),
        (
            "note",
            json!({ "type": "object", "properties": { "note": text() } }),
        ),
        ("price", shape(&[("name", text())])),
        (
            "many",
            json!({ "type": "object", "properties": {
                "pages": { "type": "array", "items": page() },
                "in": { "type": "object", "properties": { "page": page() } },
                "usual": { "type": "string", "format": "page", "default": "prices.mdx" }
            } }),
        ),
    ]);
    world.page("prices", PRICES);
    world.page_of_projects("about", ABOUT);
    world.project("Invoice export", "Sends invoices");
    world.project("a/b", "Is odd");
    world
}

fn know_price(world: &World, name: &str) {
    let record = Record {
        kind: "price".into(),
        owner: world.owner(),
        key: None,
        data: json!({ "name": name }),
        run: None,
    };
    let records = world.records();
    records.load_schemas(&world.root().join("schema")).unwrap();
    records.write(vec![record]).unwrap();
}

fn agent(id: &str, says: &str, input: &str) -> Value {
    json!({ "id": id, "brick": "agent", "from": ["run"], "input": input, "output": "read",
        "settings": { "instructions": says, "model": "haiku" } })
}

fn save(
    world: &World,
    engine: &LocalEngine,
    input: &str,
    steps: &Value,
) -> WorkflowId {
    let definition = json!({ "name": "Review", "input": input, "steps": steps });
    world.save(engine, &definition)
}

#[test]
fn an_agent_gets_the_page_as_it_was_at_the_start_of_the_run() {
    let world = world();
    let engine = world.open();
    know_price(&world, "Apple");
    let answer = r#"json {"page":"x"}"#;
    let mut second = agent("second", answer, "read");
    second["from"] = json!(["run", "first"]);
    let refused = json!({ "name": "Review", "input": "asked",
        "steps": [agent("first", answer, "read"), second] });
    // Each property has one source.
    assert_eq!(engine.check(&world.workspace, &refused).unwrap().len(), 1);

    let mut after = agent("after", answer, "asked");
    after["from"] = json!(["run"]);
    let mut waits = agent("waits", "hold on", "note");
    waits["from"] = json!(["run"]);
    let steps = json!([agent("first", answer, "read"), after, waits]);
    let workflow = save(&world, &engine, "asked", &steps);
    let input = json!({ "page": "prices.mdx", "note": "Look" });
    let run = start_with(&engine, &workflow, Some(input.clone())).unwrap();
    let kept = || world.read("SELECT pages FROM run").unwrap();
    let before = kept();
    assert!(before.contains("- Apple"), "{before}");

    // The page is another one and then gone, and the run does not know.
    know_price(&world, "Pear");
    fs::remove_file(world.root().join("pages/prices.mdx")).unwrap();
    wait(&engine, &run, |it| {
        it.steps[..2].iter().all(|it| it.state == State::Done)
    });
    for step in ["first", "after"] {
        let (asked, _) = conversation(&engine, &run, step);
        assert!(
            asked.contains("# Page prices.mdx\n\n# prices\n\n- Apple"),
            "{asked}"
        );
        assert!(asked.contains(r#""page": "prices.mdx""#), "{asked}");
        assert!(!asked.contains("Pear"), "{asked}");
    }
    // Who does not take it does not pay for it.
    let (asked, _) = conversation(&engine, &run, "waits");
    assert!(
        asked.contains("Look") && !asked.contains("Apple"),
        "{asked}"
    );
    engine.stop(&run).unwrap();
    let ended = end_of(&engine, &run);
    assert_eq!(ended.input, Some(input), "the window shows the name");
    assert_eq!(ended.project, None);
    assert_eq!(kept(), before);
}

#[test]
fn a_page_of_a_project_is_found_by_its_name_anywhere_in_the_input() {
    let world = world();
    let engine = world.open();
    know_price(&world, "Apple");
    let steps = json!([agent("a", r#"json {"page":"x"}"#, "many")]);
    let workflow = save(&world, &engine, "many", &steps);
    let input = json!({ "pages": ["projects/Invoice export/about.mdx"],
        "in": { "page": "projects/a%2Fb/about.mdx" } });
    let run = start_with(&engine, &workflow, Some(input)).unwrap();
    let ended = end_of(&engine, &run);
    assert_eq!(ended.state, State::Done, "{ended:?}");
    let (asked, _) = conversation(&engine, &run, "a");
    for expected in ["- Sends invoices", "- Is odd", "- Apple"] {
        assert!(asked.contains(expected), "{expected}: {asked}");
    }
    // The default one is said, so that it is seen which it was.
    assert_eq!(ended.input.unwrap()["usual"], "prices.mdx");
}

#[test]
fn a_page_that_cannot_be_read_costs_nothing() {
    let world = world();
    let engine = world.open();
    world.page("broken", "<List query=\"select 1 from nowhere\"/>");
    world.page("long", &"word ".repeat(50_000));
    let archived = world.project("Old", "");
    let projects = world.projects();
    projects.set_archived(&archived, true).unwrap();
    let steps = json!([agent("a", r#"json {"page":"x"}"#, "asked")]);
    let workflow = save(&world, &engine, "asked", &steps);
    for (name, why) in [
        ("nothing.mdx", "there is no page nothing.mdx"),
        (
            "broken.mdx",
            "The page broken.mdx has a mistake on the line 1",
        ),
        ("long.mdx", "200000 is the most"),
        ("../aigent.mdx", "is no name of a page"),
        (
            "projects/Invoice export/../about.mdx",
            "is no name of a page",
        ),
        ("projects/about.mdx", "A run has no project of its own"),
        ("projects/Nobody/about.mdx", "no project Nobody"),
        (
            "projects/Old/about.mdx",
            "no project Old, or it is archived",
        ),
        (
            "projects/a%2Fb/nothing.mdx",
            "there is no page projects/a%2Fb/nothing.mdx",
        ),
    ] {
        let input = Some(json!({ "page": name }));
        let error = start_with(&engine, &workflow, input).unwrap_err();
        assert!(matches!(error, Error::WrongPage(_)), "{error}");
        let error = error.to_string();
        assert!(error.contains(why) && error.contains(name), "{error}");
    }
    assert_eq!(*world.asked.lock().unwrap(), 0);
    assert_eq!(engine.runs(&world.workspace).unwrap().items, []);
}

#[test]
fn the_context_names_the_project_of_its_page() {
    let world = world();
    let engine = world.open();
    let step = |page: &str| {
        json!({ "id": "a", "brick": "agent", "output": "read", "settings": {
            "instructions": r#"json {"page":"x"}"#, "model": "haiku",
            "context": [{ "page": "prices.mdx" }, { "page": page }] } })
    };
    let run =
        world.run(&engine, &json!([step("projects/Invoice export/about.mdx")]));
    let (asked, _) = conversation(&engine, &run.id, "a");
    assert!(asked.contains("- Sends invoices"), "{asked}");
    assert!(!asked.contains("Is odd"), "{asked}");

    // As it was written when a run had a project.
    let old = json!({ "name": "Old", "steps": [step("projects/about.mdx")] });
    let problems = engine.check(&world.workspace, &old).unwrap();
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].field, "settings/context/1/page");
    assert!(problems[0].message.contains("A run has no project"));
    let refused = engine.save(&world.workspace, None, &old).unwrap_err();
    assert!(matches!(refused, Error::CannotRun(_)), "{refused}");

    // One from then is in the list and can be read, only it does not run.
    let workflow = world.save(
        &engine,
        &json!({ "name": "Old",
        "steps": [step("prices.mdx")] }),
    );
    world.write(&format!(
        "UPDATE workflow SET definition = '{}', project = 'p' WHERE id = '{workflow}'",
        old.to_string().replace('\'', "''")
    ));
    let listed = engine.workflows(&world.workspace).unwrap();
    assert!(listed.items.iter().any(|it| it.id == workflow));
    assert_eq!(listed.problems.len(), 0);
    assert_eq!(engine.definition(&workflow).unwrap(), old);
    let asked = *world.asked.lock().unwrap();
    let error = start_with(&engine, &workflow, None).unwrap_err();
    assert!(matches!(error, Error::CannotRun(_)), "{error}");
    assert!(error.to_string().contains("projects/about.mdx"), "{error}");
    assert_eq!(*world.asked.lock().unwrap(), asked);
}

#[test]
fn only_the_input_of_a_run_has_a_page() {
    let world = world();
    let engine = world.open();
    let write = |name: &str, schema: &Value| {
        let path = world.root().join(format!("schema/{name}.json"));
        fs::write(path, schema.to_string()).unwrap();
    };
    write(
        "either",
        &shape(&[("page", json!({ "anyOf": [page(), { "type": "null" }] }))]),
    );
    let problems = |definition: Value| {
        let found = engine.check(&world.workspace, &definition).unwrap();
        found
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ")
    };
    let told = problems(json!({ "name": "A", "input": "either",
        "steps": [{ "id": "a", "brick": "agent", "output": "read",
            "settings": { "instructions": "x", "model": "haiku" } }] }));
    assert_eq!(
        told,
        "input: the schema either cannot be used: a page cannot be inside of anyOf"
    );

    let mut second = agent("b", "x", "asked");
    second["from"] = json!(["a"]);
    let told = problems(json!({ "name": "A", "steps": [
        { "id": "a", "brick": "agent", "output": "read",
            "settings": { "instructions": "x", "model": "haiku" } }, second] }));
    assert!(told.contains("a page is wanted"), "{told}");
    let told = problems(json!({ "name": "A", "steps": [
        { "id": "a", "brick": "agent", "output": "asked",
            "settings": { "instructions": "x", "model": "haiku" } }] }));
    assert!(told.contains("only the input of a run can have"), "{told}");
}
