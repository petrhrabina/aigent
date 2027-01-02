//! The examples of `docs/products/workflows.md` are right.

use serde_json::Value;
use workflow::Engine as _;

use crate::support::World;

const DOCS: &str = include_str!("../../../../docs/products/workflows.md");

/// The first code after the words.
fn code_after(words: &str) -> &'static str {
    let (_, rest) = DOCS
        .split_once(words)
        .unwrap_or_else(|| panic!("the document does not have {words}"));
    let (_, code) = rest.split_once("```").unwrap();
    let (code, _) = code.split_once("\n```").unwrap();
    code.split_once('\n').unwrap().1
}

#[test]
fn the_examples_can_run() {
    let names = ["issue_ref", "issue", "findings", "review_request"];
    let schemas = names.map(|name| {
        let schema = code_after(&format!("Schéma `{name}.json`"));
        (name, serde_json::from_str(schema).unwrap())
    });
    let world = World::new(&schemas);
    world.page("rules", code_after("Šablona `rules.mdx`"));
    let engine = world.open();
    for example in ["## Příklad\n", "## Příklad se stránkou projektu\n"] {
        let definition: Value = serde_json::from_str(code_after(example)).unwrap();
        assert_eq!(engine.check(&world.workspace, &definition).unwrap(), []);
        world.save(&engine, &definition);
    }
}
