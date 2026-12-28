//! The types against the examples of the contract: each example is read and written again
//! without a loss.

use bridge::session::{SessionUpdate, ToolCallContent};
use bridge::{
    Initialize, Method, Notification, RpcError, agent, docs, fake_bridge::examples,
    workflow,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

/// `value` with all numbers of one kind: JSON does not tell 64 from 64.0.
fn same_numbers(value: Value) -> Value {
    match value {
        Value::Number(number) => json!(number.as_f64()),
        Value::Array(items) => items.into_iter().map(same_numbers).collect(),
        Value::Object(fields) => fields
            .into_iter()
            .map(|(name, value)| (name, same_numbers(value)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        other => other,
    }
}

fn round_trip<T: Serialize + DeserializeOwned>(name: &str, value: &Value) -> T {
    let read: T = serde_json::from_value(value.clone())
        .unwrap_or_else(|err| panic!("{name}: {err} in {value}"));
    assert_eq!(
        same_numbers(serde_json::to_value(&read).unwrap()),
        same_numbers(value.clone()),
        "{name}"
    );
    read
}

/// Reads the example as the method `M`, if it is one of it.
fn is_of<M: Method>(name: &str, example: &Value) -> bool {
    if example["method"] != M::NAME {
        return false;
    }
    round_trip::<M>(name, &example["params"]);
    match example.get("error") {
        Some(error) => {
            round_trip::<RpcError>(name, error);
        }
        None => {
            round_trip::<M::Result>(name, &example["result"]);
        }
    }
    true
}

/// How a type reads the examples of its method.
type Read = fn(&str, &Value) -> bool;

/// All methods, with the side that sends them.
const METHODS: [(&str, Read); 33] = [
    ("aigent", is_of::<Initialize>),
    ("aigent", is_of::<agent::Threads>),
    ("aigent", is_of::<agent::New>),
    ("aigent", is_of::<agent::Load>),
    ("aigent", is_of::<agent::Prompt>),
    ("aigent", is_of::<agent::Cancel>),
    ("aigent", is_of::<agent::Configure>),
    ("aigent", is_of::<agent::Rewind>),
    ("aigent", is_of::<agent::StopTask>),
    ("aigent", is_of::<agent::Close>),
    ("aigent", is_of::<agent::Rename>),
    ("aigent", is_of::<agent::Archive>),
    ("aigent", is_of::<agent::Profiles>),
    ("aigent", is_of::<agent::Usage>),
    ("bridge", is_of::<agent::Permission>),
    ("bridge", is_of::<agent::Question>),
    ("aigent", is_of::<docs::Pages>),
    ("aigent", is_of::<docs::Render>),
    ("aigent", is_of::<docs::Build>),
    ("aigent", is_of::<workflow::Tasks>),
    ("aigent", is_of::<workflow::List>),
    ("aigent", is_of::<workflow::Runs>),
    ("aigent", is_of::<workflow::Show>),
    ("aigent", is_of::<workflow::Prepare>),
    ("aigent", is_of::<workflow::Start>),
    ("aigent", is_of::<workflow::Cancel>),
    ("aigent", is_of::<workflow::Archive>),
    ("aigent", is_of::<workflow::ArchiveTask>),
    ("aigent", is_of::<workflow::Board>),
    ("aigent", is_of::<workflow::Drafts>),
    ("aigent", is_of::<workflow::ApproveDraft>),
    ("aigent", is_of::<workflow::SendDrafts>),
    ("aigent", is_of::<workflow::SaveExample>),
];

#[test]
fn each_request_has_an_example_and_reads_it_without_a_loss() {
    let examples = examples();
    let requests: Vec<_> = examples
        .iter()
        .filter(|(_, example)| example["kind"] == "request")
        .collect();
    let mut read = 0;
    for (from, is_of) in METHODS {
        let of_method: Vec<_> = requests
            .iter()
            .filter(|(name, example)| is_of(name, example))
            .collect();
        assert!(!of_method.is_empty(), "a method has no example");
        for (name, example) in &of_method {
            assert_eq!(example["from"], from, "{name}");
        }
        read += of_method.len();
    }
    assert_eq!(read, requests.len(), "an example is of no method");
}

#[test]
fn each_notification_is_read_without_a_loss() {
    for (name, example) in &examples() {
        if example["kind"] != "notification" {
            continue;
        }
        assert_eq!(example["from"], "bridge", "{name}");
        // It is JSON-RPC's own and the client's alone.
        if example["method"] == "$/cancelRequest" {
            continue;
        }
        let message = json!({
            "method": example["method"], "params": example["params"],
        });
        let read = round_trip::<Notification>(name, &message);
        // What is not understood is kept, so it would pass above.
        if let Notification::AgentUpdate(agent::Update { update, .. }) = read {
            assert!(!matches!(update, SessionUpdate::Unknown(_)), "{name}");
            if let SessionUpdate::ToolCall(call) = update {
                let unknown =
                    |content: &_| matches!(content, ToolCallContent::Unknown(_));
                assert!(!call.content.iter().any(unknown), "{name}");
            }
        }
    }
}

#[test]
fn the_blocks_are_known_but_the_one_that_is_not() {
    fn unknown(blocks: &[docs::Block]) -> usize {
        blocks
            .iter()
            .map(|block| match block {
                docs::Block::Unknown(_) => 1,
                docs::Block::Details { blocks, .. } => unknown(blocks),
                docs::Block::List { items, .. } => items
                    .iter()
                    .filter_map(|item| item.blocks.as_deref())
                    .map(unknown)
                    .sum(),
                _ => 0,
            })
            .sum()
    }
    let mut pages = 0;
    for (name, example) in &examples() {
        if example["method"] == docs::Render::NAME {
            let result: docs::Rendered = round_trip(name, &example["result"]);
            let expected = usize::from(name == "docs.render.unknown.json");
            assert_eq!(unknown(&result.page.blocks), expected, "{name}");
            pages += 1;
        }
    }
    assert!(pages > 7, "a page for each type of block: {pages}");
}
