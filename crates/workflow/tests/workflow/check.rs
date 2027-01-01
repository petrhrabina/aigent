//! What is told when a workflow is made.

use serde_json::{Value, json};
use workflow::{Engine as _, Error, Joint, LocalEngine};

use crate::support::{World, shape, start_with, text, whole};

fn world() -> World {
    let world = World::new(&[
        ("id", shape(&[("id", whole())])),
        ("ticket", shape(&[("title", text()), ("day", text())])),
        ("titled", shape(&[("title", text())])),
        ("numbered", shape(&[("title", whole())])),
        (
            "wide",
            json!({ "type": "object", "properties": { "note": text() } }),
        ),
    ]);
    world.page(
        "about",
        "<Section title=\"A\" id=\"a\">\n\nText\n\n</Section>",
    );
    world
}

fn definition() -> Value {
    json!({
        "name": "Research",
        "input": "id",
        "steps": [
            {
                "id": "ticket", "brick": "fetch", "from": ["run"], "input": "id",
                "output": "ticket",
                "settings": {
                    "url": "https://example.com/tickets/{{id}}",
                    "headers": { "Authorization": { "variable": "TOKEN" } },
                    "pick": { "title": { "path": "$.title" }, "day": { "regex": "\\d+" } }
                }
            },
            {
                "id": "analysis", "brick": "agent", "from": ["ticket"], "input": "titled",
                "output": "titled", "record": { "key": "title" },
                "settings": {
                    "instructions": "Look", "model": "haiku",
                    "context": [{ "page": "about.mdx", "section": "a" }]
                }
            }
        ]
    })
}

/// The problems as `step field: message`.
fn problems(engine: &LocalEngine, world: &World, definition: &Value) -> Vec<String> {
    let found = engine.check(&world.workspace, definition).unwrap();
    found
        .into_iter()
        .map(|it| {
            let step = it.step.unwrap_or_else(|| "-".to_string());
            format!("{step} {}: {}", it.field, it.message)
        })
        .collect()
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "it is a table of cases and one loop over them"
)]
fn each_mistake_is_told_with_its_step_and_field() {
    let world = world();
    let engine = world.open();
    assert_eq!(problems(&engine, &world, &definition()), [""; 0]);

    let another = json!({ "id": "analysis", "brick": "fetch", "output": "wide",
        "settings": { "url": "https://example.com" } });
    // Where the change is, what is there then, and how the only problem begins.
    let cases = [
        ("/name", json!(" "), "- name: the workflow needs a name"),
        ("/name", json!(5), "- : invalid type"),
        ("/steps", json!([]), "- steps: the workflow needs a step"),
        (
            "/input",
            json!("nothing"),
            "- input: there is no schema nothing",
        ),
        (
            "/steps/1/brick",
            json!("magic"),
            "analysis brick: there is no brick magic, only agent, fetch",
        ),
        (
            "/steps/1/output",
            json!("nothing"),
            "analysis output: there is no schema nothing",
        ),
        (
            "/steps/1/id",
            json!("A b"),
            "A b id: it can have only small",
        ),
        (
            "/steps/1/id",
            json!("run"),
            "run id: it can have only small",
        ),
        (
            "/steps/1/id",
            json!("../up"),
            "../up id: it can have only small",
        ),
        (
            "/steps/1/from",
            json!(["nobody"]),
            "analysis from: there is no step nobody",
        ),
        (
            "/steps/1/from",
            json!(["ticket", "ticket"]),
            "analysis from: ticket is there twice",
        ),
        (
            "/steps/1/from",
            json!([]),
            "analysis from: it does not say where",
        ),
        (
            "/steps/1/from",
            json!(["analysis"]),
            "analysis from: the steps wait for each other: analysis",
        ),
        // Joints.
        (
            "/steps/1/input",
            json!("numbered"),
            "analysis input: title: it is string, and integer is wanted",
        ),
        (
            "/steps/1/from",
            json!(["run"]),
            "analysis input: title is not in id",
        ),
        // The settings of an agent.
        (
            "/steps/1/settings",
            json!({ "model": "haiku" }),
            "analysis settings/instructions: \"instructions\" is a required property",
        ),
        (
            "/steps/1/settings/effort",
            json!("huge"),
            "analysis settings/effort: ",
        ),
        (
            "/steps/1/settings/max_cost_usd",
            json!(0),
            "analysis settings/max_cost_usd: ",
        ),
        (
            "/steps/1/settings/tools",
            json!(["Read"]),
            "analysis settings/tools: Read needs a folder",
        ),
        (
            "/steps/1/settings/context/0/page",
            json!("../../secret.mdx"),
            "analysis settings/context/0/page: ",
        ),
        (
            "/steps/1/settings/context/0/page",
            json!("nothing.mdx"),
            "analysis settings/context/0/page: there is no page nothing.mdx",
        ),
        (
            "/steps/1/settings/context/0/section",
            json!("b"),
            "analysis settings/context/0/page: the page about.mdx has no section b",
        ),
        (
            "/steps/1/record/key",
            json!("day"),
            "analysis record/key: day has to be a required text",
        ),
        // The settings of a request.
        (
            "/steps/0/settings/url",
            json!("https://{{id}}.example.com"),
            "ticket settings/url: ",
        ),
        (
            "/steps/0/settings/url",
            json!("https://example.com{{id}}"),
            "ticket settings/url: the server cannot come from the input",
        ),
        (
            "/steps/0/settings/url",
            json!("file:///etc/passwd"),
            "ticket settings/url: only http and https",
        ),
        (
            "/steps/0/settings/url",
            json!("https://me:pass@example.com"),
            "ticket settings/url: a password cannot be in the URL",
        ),
        (
            "/steps/0/settings/url",
            json!("https://example.com/{{name}}"),
            "ticket settings/url: name is not in id",
        ),
        (
            "/steps/0/settings/body",
            json!({ "a": ["{{name}}"] }),
            "ticket settings/body/a/0: name is not in id",
        ),
        (
            "/steps/0/settings/headers/Authorization",
            json!("Bearer abc"),
            "ticket settings/headers/Authorization: it is a secret",
        ),
        (
            "/steps/0/settings/pick/title",
            json!({ "path": "title[" }),
            "ticket settings/pick/title: the path cannot be read",
        ),
        (
            "/steps/0/settings/pick/title",
            json!({ "regex": "(" }),
            "ticket settings/pick/title: ",
        ),
        (
            "/steps/0/settings/pick/title",
            json!({ "regex": "a", "path": "$" }),
            "ticket settings/pick/title: ",
        ),
        (
            "/steps/0/settings/pick",
            json!({ "title": { "path": "$.title" } }),
            "ticket settings/pick: ticket requires day",
        ),
        (
            "/steps/0/settings/pick/more",
            json!({ "path": "$.more" }),
            "ticket settings/pick/more: more is not in ticket",
        ),
    ];
    for (place, value, expected) in cases {
        let mut changed = definition();
        let (parent, name) = place.rsplit_once('/').unwrap();
        let parent = changed.pointer_mut(parent).unwrap();
        match parent {
            Value::Array(items) => {
                items[name.parse::<usize>().unwrap()] = value.clone();
            }
            parent => parent[name] = value.clone(),
        }
        // A cycle of one step is also a step that takes its own output, which fits.
        let found = problems(&engine, &world, &changed);
        assert_eq!(found.len(), 1, "{place} {value}: {found:?}");
        assert!(found[0].starts_with(expected), "{place} {value}: {found:?}");
        let refused = engine.save(&world.workspace, None, &changed);
        assert!(refused.is_err(), "{place} {value}");
    }

    let mut twice = definition();
    twice["steps"].as_array_mut().unwrap().push(another);
    let found = problems(&engine, &world, &twice);
    assert_eq!(found, ["analysis id: another step has the same"]);
}

#[test]
fn steps_that_wait_for_each_other_are_told() {
    let world = world();
    let engine = world.open();
    let step = |id: &str, from: &[&str]| {
        json!({ "id": id, "brick": "fetch", "from": from, "output": "wide",
            "settings": { "url": "https://example.com" } })
    };
    let steps = [step("a", &[]), step("b", &["a", "c"]), step("c", &["b"])];
    let found =
        problems(&engine, &world, &json!({ "name": "Test", "steps": steps }));
    let reason = "from: the steps wait for each other: b, c";
    assert_eq!(found, [format!("b {reason}"), format!("c {reason}")]);
}

#[test]
fn the_input_of_a_run_is_checked_before_it_begins() {
    let world = world();
    let engine = world.open();
    let workflow = world.save(&engine, &definition());
    for (input, reason) in [
        (None, "needs the input id"),
        (
            Some(json!({ "id": "x" })),
            "does not fit the schema id: /id: ",
        ),
    ] {
        let error = start_with(&engine, &workflow, input).unwrap_err();
        assert!(error.to_string().contains(reason), "{error}");
    }
    let mut without = definition();
    without["steps"] = json!([{ "id": "a", "brick": "fetch", "output": "wide",
        "settings": { "url": "https://example.com" } }]);
    without.as_object_mut().unwrap().remove("input");
    let workflow = world.save(&engine, &without);
    let input = Some(json!({ "id": 1 }));
    let error = start_with(&engine, &workflow, input).unwrap_err();
    assert!(error.to_string().contains("takes no input"), "{error}");
    assert_eq!(engine.runs(&world.workspace).unwrap().items, []);
}

#[test]
fn only_steps_that_can_give_something_are_offered() {
    let world = world();
    let engine = world.open();
    let mut definition = definition();
    let more = json!({ "id": "other", "brick": "fetch", "output": "titled",
        "settings": { "url": "https://example.com" } });
    definition["steps"].as_array_mut().unwrap().push(more);
    engine.check(&world.workspace, &definition).unwrap();
    let said = |definition: &Value, step: &str| -> Vec<String> {
        let joints = engine.joints(definition).into_iter();
        let of_step = joints.filter(|it| it.step == step);
        of_step
            .map(|it| {
                let problem = it.problem.unwrap_or_else(|| "fits".to_string());
                format!("{}: {problem}", it.from)
            })
            .collect()
    };
    // What it takes already is no reason against itself.
    assert_eq!(
        said(&definition, "analysis"),
        [
            "run: id has nothing of what titled takes",
            "ticket: fits",
            "other: title comes from ticket already",
        ]
    );
    assert_eq!(
        said(&definition, "ticket")[1],
        "analysis: analysis waits for this step"
    );
    // One that takes nothing can wait for anybody.
    let waiting = said(&definition, "other");
    assert!(waiting.iter().all(|it| it.ends_with(": fits")));
    definition["steps"][1]["input"] = json!("numbered");
    let found = said(&definition, "analysis");
    assert_eq!(
        found[1],
        "ticket: title: it is string, and integer is wanted"
    );
    definition["input"] = Value::Null;
    let found = said(&definition, "ticket");
    assert_eq!(found[0], "run: the workflow has no input");
    assert_eq!(engine.joints(&json!({ "steps": 5 })), [] as [Joint; 0]);
}

#[test]
fn a_run_that_costs_more_than_was_agreed_does_not_begin() {
    let world = world();
    let engine = world.open();
    let agent = |id: &str| {
        json!({ "id": id, "brick": "agent", "output": "titled",
            "settings": { "instructions": "a", "model": "haiku", "max_cost_usd": 5.5 } })
    };
    let definition = json!({ "name": "Test", "steps": [agent("a"), agent("b")] });
    let workflow = world.save(&engine, &definition);
    // The tests agree to ten dollars.
    let error = start_with(&engine, &workflow, None).unwrap_err();
    assert!(matches!(error, Error::Dearer(_)), "{error}");
    assert!(error.to_string().contains("can cost 11.00 USD"), "{error}");
    assert_eq!(engine.runs(&world.workspace).unwrap().items, []);
    assert_eq!(engine.busy(), []);
}
