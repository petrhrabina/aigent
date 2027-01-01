//! Messages of Claude as items: a live conversation, the same one stored, and the samples of real
//! messages from `crates/claude_agent`.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use claude_agent::Message;
use diagnostics::capture;
use serde_json::{Value, json};
use transcript::{
    Item, ItemContent, ItemId, Outcome, Reader, Subagent, ToolState, ToolUse,
    TurnEnd,
};

fn message(value: Value) -> Message {
    serde_json::from_value(value).unwrap()
}

/// The time of the message number `second`, in the form of Claude Code.
fn stamp(second: u64) -> String {
    format!("2026-01-02T03:04:{second:02}.000Z")
}

fn time(second: u64) -> SystemTime {
    let time = stamp(second).parse::<jiff::Timestamp>().unwrap();
    SystemTime::try_from(time).unwrap()
}

/// One block of an answer, whole.
fn says(second: u64, api_id: &str, parent: Option<&str>, block: &Value) -> Message {
    message(json!({
        "type": "assistant", "uuid": format!("{api_id}-{second}"), "session_id": "s",
        "parent_tool_use_id": parent, "timestamp": stamp(second),
        "message": { "id": api_id, "model": "claude", "role": "assistant", "content": [block] },
    }))
}

fn text(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

fn thought(text: &str) -> Value {
    json!({ "type": "thinking", "thinking": text, "signature": "x" })
}

fn call(id: &str, name: &str, input: &Value) -> Value {
    json!({ "type": "tool_use", "id": id, "name": name, "input": input })
}

fn told(second: u64, id: &str, parent: Option<&str>, content: &Value) -> Message {
    message(json!({
        "type": "user", "uuid": id, "session_id": "s", "parent_tool_use_id": parent,
        "timestamp": stamp(second), "message": { "role": "user", "content": content },
    }))
}

fn result_of(
    second: u64,
    call: &str,
    parent: Option<&str>,
    output: &str,
    is_error: bool,
) -> Message {
    let block = json!({
        "type": "tool_result", "tool_use_id": call, "content": output, "is_error": is_error,
    });
    told(second, &format!("result-{call}"), parent, &json!([block]))
}

fn piece(event: &Value) -> Message {
    message(json!({
        "type": "stream_event", "uuid": "p", "session_id": "s", "parent_tool_use_id": null,
        "event": event,
    }))
}

fn begins(api_id: &str) -> Message {
    piece(&json!({ "type": "message_start", "message": { "id": api_id } }))
}

fn delta(index: u64, delta: &Value) -> Message {
    piece(&json!({ "type": "content_block_delta", "index": index, "delta": delta }))
}

fn part(index: u64, text: &str) -> Message {
    delta(index, &json!({ "type": "text_delta", "text": text }))
}

fn turn_end(fields: &Value) -> Message {
    let mut end = json!({
        "type": "result", "subtype": "success", "is_error": false, "session_id": "s", "uuid": "r",
        "duration_ms": 1500.0, "total_cost_usd": 0.25,
    });
    let known = end.as_object_mut().unwrap();
    known.extend(fields.as_object().unwrap().clone());
    message(end)
}

fn read(reader: &mut Reader, messages: &[Message]) {
    for message in messages {
        reader.read(message);
    }
}

fn contents(reader: &Reader) -> Vec<ItemContent> {
    let items = reader.items().iter();
    items.map(|item| item.content.clone()).collect()
}

fn tool(reader: &Reader, id: &str) -> ToolUse {
    match content(reader.items(), id) {
        ItemContent::Tool(tool) => tool.clone(),
        other => panic!("{other:?}"),
    }
}

fn subagent(reader: &Reader, id: &str) -> Subagent {
    match content(reader.items(), id) {
        ItemContent::Subagent(agent) => agent.clone(),
        other => panic!("{other:?}"),
    }
}

fn content<'a>(items: &'a [Arc<Item>], id: &str) -> &'a ItemContent {
    let item = items.iter().find(|item| item.id.as_str() == id);
    &item
        .unwrap_or_else(|| panic!("no {id} in {items:#?}"))
        .content
}

fn ids(ids: &[&str]) -> Vec<ItemId> {
    ids.iter().map(|id| ItemId::new(*id)).collect()
}

fn end(outcome: Outcome) -> ItemContent {
    ItemContent::TurnEnd(TurnEnd {
        edits: Vec::new(),
        outcome,
        elapsed: None,
        cost_usd: None,
    })
}

/// A stored conversation does not have the numbers.
fn without_numbers(items: &[Arc<Item>]) -> Vec<Item> {
    let mut items: Vec<_> = items.iter().map(|item| Item::clone(item)).collect();
    for item in &mut items {
        if let ItemContent::TurnEnd(end) = &mut item.content {
            (end.elapsed, end.cost_usd) = (None, None);
        }
    }
    items
}

#[test]
fn a_streamed_answer_grows_and_the_whole_one_takes_its_place() {
    let capture = capture("transcript-stream");
    let mut reader = Reader::default();
    assert_eq!(reader.sent("u", "Hi", time(0)), ids(&["u"]));
    assert_eq!(reader.read(&begins("m")), []);
    let thinks = |text: &str| {
        delta(0, &json!({ "type": "thinking_delta", "thinking": text }))
    };
    assert_eq!(reader.read(&thinks("Let me ")), ids(&["m/thinking-0"]));
    reader.read(&thinks("think"));
    let signature = json!({ "type": "signature_delta", "signature": "x" });
    assert_eq!(reader.read(&delta(0, &signature)), []);
    reader.read(&says(1, "m", None, &thought("Let me think")));

    // Many parts, and each says which item has grown.
    let words: Vec<String> = (0..200).map(|word| format!("word{word} ")).collect();
    let before = reader.items().to_vec();
    for word in &words {
        assert_eq!(reader.read(&part(1, word)), ids(&["m/text-0"]));
    }
    let answer = words.concat();
    assert_eq!(
        *content(reader.items(), "m/text-0"),
        ItemContent::Assistant(answer.clone())
    );
    // The items that have not changed are the same ones, so the window leaves them alone.
    assert!(Arc::ptr_eq(&before[0], &reader.items()[0]));
    assert!(Arc::ptr_eq(&before[1], &reader.items()[1]));
    assert!(reader.items()[2].time.is_none());

    // A tool has its name before its parameters.
    let start =
        json!({ "type": "tool_use", "id": "t", "name": "Bash", "input": {} });
    reader.read(&says(2, "m", None, &text(&answer)));
    reader.read(&piece(
        &json!({ "type": "content_block_start", "index": 2, "content_block": start }),
    ));
    let json = json!({ "type": "input_json_delta", "partial_json": "{\"comm" });
    assert_eq!(reader.read(&delta(2, &json)), []);
    assert_eq!(tool(&reader, "t").name, "Bash");
    assert_eq!(tool(&reader, "t").subject, "");
    let bash = call("t", "Bash", &json!({ "command": "ls" }));
    assert_eq!(reader.read(&says(3, "m", None, &bash)), ids(&["t"]));
    assert_eq!(tool(&reader, "t").subject, "ls");

    // Another message of the API begins to count anew.
    reader.read(&result_of(5, "t", None, "a.txt", false));
    reader.read(&begins("n"));
    reader.read(&part(0, "Done"));
    let known: Vec<_> = reader.items().iter().map(|it| it.id.as_str()).collect();
    assert_eq!(known, ["u", "m/thinking-0", "m/text-0", "t", "n/text-0"]);
    assert_eq!(tool(&reader, "t").elapsed, Some(Duration::from_secs(2)));
    capture.expect_errors(&[]);
}

#[test]
fn tools_side_by_side_get_their_own_results() {
    let mut reader = Reader::default();
    reader.sent("u", "Look", time(0));
    let read_file =
        |id: &str, path: &str| call(id, "Read", &json!({ "file_path": path }));
    read(
        &mut reader,
        &[
            says(1, "m", None, &read_file("a", "/a.rs")),
            says(1, "m", None, &read_file("b", "/b.rs")),
            // The second one is the first to end.
            result_of(2, "b", None, "File does not exist.", true),
            // The rest of the message comes after a result.
            says(
                3,
                "m",
                None,
                &call("c", "Bash", &json!({ "command": "make" })),
            ),
            result_of(4, "a", None, "1\tfn a() {}", false),
        ],
    );
    let (a, b) = (tool(&reader, "a"), tool(&reader, "b"));
    assert_eq!((a.state, b.state), (ToolState::Done, ToolState::Failed));
    assert_eq!(a.output.as_deref(), Some("fn a() {}"));
    assert_eq!(a.language, "rs");
    assert_eq!(b.output.as_deref(), Some("File does not exist."));
    assert_eq!(tool(&reader, "c").state, ToolState::Running);

    let progress = |seconds: f64| {
        message(json!({
            "type": "tool_progress", "tool_use_id": "c", "tool_name": "Bash",
            "elapsed_time_seconds": seconds,
        }))
    };
    assert_eq!(reader.read(&progress(30.0)), ids(&["c"]));
    assert_eq!(tool(&reader, "c").elapsed, Some(Duration::from_secs(30)));
}

/// What a subagent says, the same live and stored.
fn of_subagent(parent: Option<&str>) -> Vec<Message> {
    let grep = call("inner", "Grep", &json!({ "pattern": "fn" }));
    vec![
        told(4, "task", parent, &json!([text("Look around")])),
        says(5, "h1", parent, &text("I will search.")),
        says(6, "h1", parent, &grep),
        result_of(7, "inner", parent, "a.rs", false),
        says(8, "h2", parent, &text("Found it")),
    ]
}

fn with_subagent(is_live: bool) -> Vec<Message> {
    let task = json!({
        "description": "Look", "prompt": "Look around", "subagent_type": "Explore",
    });
    let mut messages = vec![says(2, "m", None, &call("agent", "Task", &task))];
    if is_live {
        messages.extend(of_subagent(Some("agent")));
    }
    let report = json!([{
        "type": "tool_result", "tool_use_id": "agent",
        "content": [text("Found it"), text("agentId: a1 (use SendMessage)")],
    }]);
    messages.push(told(9, "report", None, &report));
    messages.push(says(10, "n", None, &text("It is in a.rs")));
    messages
}

#[test]
fn a_subagent_has_its_items_inside() {
    let mut reader = Reader::default();
    reader.sent("u", "Delegate", time(0));
    let live = with_subagent(true);
    read(&mut reader, &live[..4]);
    // It works, and so does its tool. A change inside is a change of the subagent.
    assert_eq!(subagent(&reader, "agent").state, ToolState::Running);
    assert_eq!(reader.read(&live[4]), ids(&["agent"]));
    read(&mut reader, &live[5..]);

    let agent = subagent(&reader, "agent");
    assert_eq!(
        (agent.name.as_str(), agent.task.as_str()),
        ("Explore", "Look")
    );
    assert_eq!(agent.state, ToolState::Done);
    assert_eq!(agent.report.as_deref(), Some("Found it"));
    // The task is not among its items once more.
    let inside: Vec<_> = agent.items.iter().map(|it| it.id.as_str()).collect();
    assert_eq!(inside, ["h1/text-0", "inner", "h2/text-0"]);

    // A stored conversation does not have the inside, it is read on its own.
    let mut stored = Reader::stored(&with_subagent(false));
    assert_eq!(subagent(&stored, "agent").items, [] as [Arc<Item>; 0]);
    assert_eq!(stored.read_subagent(&of_subagent(None)), ids(&["agent"]));
    assert_eq!(subagent(&stored, "agent"), agent);
}

#[test]
fn an_interrupted_turn_stops_what_ran() {
    let mut reader = Reader::default();
    reader.sent("u", "Count", time(0));
    let sleep = json!({ "command": "sleep 60" });
    read(
        &mut reader,
        &[
            begins("m"),
            part(0, "One two"),
            says(1, "m", None, &text("One two")),
            says(2, "m", None, &call("t", "Bash", &sleep)),
            told(
                3,
                "stop",
                None,
                &json!([text("[Request interrupted by user]")]),
            ),
            turn_end(&json!({
                "subtype": "error_during_execution", "is_error": true, "errors": ["internal"],
            })),
        ],
    );
    assert_eq!(tool(&reader, "t").state, ToolState::Stopped);
    let all = contents(&reader);
    assert_eq!(all[3], ItemContent::Stopped);
    // The reason is known, so what Claude Code says to it is not an error for the user.
    assert_eq!(
        all[4..],
        [ItemContent::TurnEnd(TurnEnd {
            edits: Vec::new(),
            outcome: Outcome::Stopped,
            elapsed: Some(Duration::from_millis(1500)),
            cost_usd: Some(0.25),
        })]
    );

    // Stopped before Claude has said anything, then only the end of the turn knows.
    reader.sent("v", "Again", time(9));
    reader.read(&turn_end(&json!({
        "subtype": "error_during_execution", "is_error": true, "uuid": "r2",
        "terminal_reason": "aborted_streaming",
    })));
    assert_eq!(*content(reader.items(), "r2"), ItemContent::Stopped);
}

#[test]
fn an_error_is_shown_once_with_its_reason() {
    let refused = "API Error: 529 Overloaded";
    let from_api = message(json!({
        "type": "assistant", "uuid": "e", "session_id": "s", "error": "overloaded",
        "timestamp": stamp(1),
        "message": { "id": "x", "model": "<synthetic>", "content": [text(refused)] },
    }));
    let mut reader = Reader::default();
    reader.sent("u", "Hi", time(0));
    reader.read(&from_api);
    reader.read(&turn_end(&json!({
        "is_error": true, "result": refused, "total_cost_usd": 0.0,
    })));
    let error = ItemContent::Error(refused.to_string());
    let shown = without_numbers(reader.items());
    assert_eq!(shown[1].content, error);
    assert_eq!(shown[2].content, end(Outcome::Failed));
    assert_eq!(shown.len(), 3);

    // The stored form does not have the field `error`.
    let mut stored = serde_json::to_value(&from_api).unwrap();
    stored.as_object_mut().unwrap().remove("error");
    let stored = [told(0, "u", None, &json!("Hi")), message(stored)];
    let stored = Reader::stored(&stored);
    assert_eq!(without_numbers(stored.items()), shown);

    // What Claude itself did not say is in the end of the turn, and the cost is of this turn only.
    reader.sent("v", "Go on", time(5));
    reader.read(&says(6, "m", None, &text("Working")));
    reader.read(&turn_end(&json!({
        "subtype": "error_max_turns", "is_error": true, "uuid": "r1", "total_cost_usd": 1.0,
    })));
    let reason = "Claude has reached the limit of turns".to_string();
    assert_eq!(*content(reader.items(), "r1"), ItemContent::Error(reason));
    reader.sent("w", "And on", time(7));
    reader.read(&says(8, "n", None, &text("Done")));
    reader.read(&turn_end(&json!({ "total_cost_usd": 1.5 })));
    let ItemContent::TurnEnd(last) = content(reader.items(), "w/end") else {
        panic!("no end");
    };
    assert_eq!((last.outcome, last.cost_usd), (Outcome::Done, Some(0.5)));
}

#[test]
fn a_conversation_is_the_same_live_and_stored() {
    let capture = capture("transcript-same");
    let edit = json!({ "file_path": "/a.rs", "new_string": "2", "old_string": "1" });
    let answered = [
        says(1, "m1", None, &thought("Hm")),
        says(2, "m1", None, &text("I will look.")),
        says(
            3,
            "m1",
            None,
            &call("t1", "Bash", &json!({ "command": "ls" })),
        ),
        says(3, "m1", None, &call("t2", "Edit", &edit)),
        result_of(4, "t2", None, "No permission", true),
        result_of(5, "t1", None, "a.rs", false),
        says(6, "m2", None, &text("First")),
        says(7, "m2", None, &text("Second")),
    ];
    let interrupted = [
        says(
            21,
            "m3",
            None,
            &call("t3", "Bash", &json!({ "command": "sleep 9" })),
        ),
        told(
            22,
            "stop",
            None,
            &json!([text("[Request interrupted by user for tool use]")]),
        ),
    ];

    let mut live = Reader::default();
    live.sent("u1", "Fix it", time(0));
    live.read(&message(
        json!({ "type": "system", "subtype": "init", "uuid": "i" }),
    ));
    // The thoughts end before the text begins.
    read(&mut live, &[begins("m1"), answered[0].clone()]);
    read(&mut live, &[part(1, "I will"), part(1, " look.")]);
    read(&mut live, &answered[1..]);
    live.read(&turn_end(&json!({})));
    live.sent("u2", "/compact now", time(10));
    live.read(&turn_end(&json!({})));
    live.sent("u3", "And this", time(20));
    read(&mut live, &interrupted);
    live.read(&turn_end(&json!({ "is_error": true })));

    let command =
        "<command-name>/compact</command-name>\n<command-args>now</command-args>";
    let summary = json!({
        "type": "user", "uuid": "c", "isCompactSummary": true, "message": { "content": "So far" },
    });
    let mut stored = vec![told(0, "u1", None, &json!("Fix it"))];
    stored.extend(answered);
    stored.push(message(summary));
    stored.push(told(10, "u2", None, &json!(command)));
    stored.push(told(20, "u3", None, &json!([text("And this")])));
    stored.extend(interrupted);
    let mut stored = Reader::stored(&stored);

    assert_eq!(
        without_numbers(live.items()),
        without_numbers(stored.items())
    );
    assert_eq!(live.items().len(), 14);

    // A stored conversation goes on as a live one. What was sent and comes back is there once.
    stored.sent("u4", "More", time(30));
    assert_eq!(stored.read(&told(31, "u4", None, &json!("More"))), []);
    read(&mut stored, &[begins("m4"), part(0, "Yes")]);
    assert_eq!(
        stored.read(&says(32, "m4", None, &text("Yes"))),
        ids(&["m4/text-0"])
    );
    assert_eq!(stored.items().len(), 16);
    capture.expect_errors(&[]);
}

#[test]
fn a_message_sent_before_the_end_leaves_the_numbers_where_they_belong() {
    let mut reader = Reader::default();
    reader.sent("u", "One", time(0));
    reader.read(&says(1, "m", None, &text("1")));
    reader.sent("v", "Two", time(2));
    reader.read(&turn_end(&json!({ "user_message_uuid": "u" })));
    let ItemContent::TurnEnd(first) = content(reader.items(), "u/end") else {
        panic!("no end");
    };
    assert_eq!(first.cost_usd, Some(0.25));
    reader.read(&says(3, "n", None, &text("2")));
    reader.read(&turn_end(
        &json!({ "user_message_uuid": "v", "total_cost_usd": 0.75 }),
    ));
    let ItemContent::TurnEnd(second) = content(reader.items(), "v/end") else {
        panic!("no end");
    };
    assert_eq!(second.cost_usd, Some(0.5));
}

#[test]
fn a_message_read_inside_of_a_turn_does_not_end_it() {
    let bash = json!({ "command": "ls" });
    let first = [
        says(2, "m1", None, &call("t1", "Bash", &bash)),
        result_of(3, "t1", None, "a.txt", false),
    ];
    let last = says(5, "m2", None, &text("Both"));
    let mut live = Reader::default();
    live.sent("u1", "First", time(1));
    read(&mut live, &first);
    assert_eq!(live.last_answer(), None);
    assert_eq!(live.taken_in("u2", "And this", time(4)), ids(&["u2"]));
    assert_eq!(live.taken_in("u2", "And this", time(4)), ids(&[]));
    read(&mut live, std::slice::from_ref(&last));
    read(
        &mut live,
        &[turn_end(&json!({ "user_message_uuid": "u1" }))],
    );
    assert_eq!(live.last_answer(), Some("Both"));
    let ends = contents(&live);
    let ends = ends
        .iter()
        .filter(|it| matches!(it, ItemContent::TurnEnd(_)));
    assert_eq!(ends.count(), 1);

    let mut taken = json!({
        "type": "user", "uuid": "u2", "timestamp": stamp(4), "is_mid_turn": true,
        "message": { "role": "user", "content": "And this" },
    });
    let stored = |taken: &Value| {
        let [call, result] = first.clone();
        let asked = told(1, "u1", None, &json!("First"));
        Reader::stored(&[asked, call, result, message(taken.clone()), last.clone()])
    };
    assert_eq!(
        without_numbers(stored(&taken).items()),
        without_numbers(live.items())
    );
    taken["is_mid_turn"] = json!(false);
    assert_eq!(stored(&taken).items().len(), live.items().len() + 1);
}

#[test]
fn a_command_of_claude_code_is_answered_and_does_not_fail() {
    // `/context`: Claude Code answers by itself, with the same model as when it tells of an error.
    let own = |command: &str| {
        message(json!({
            "type": "assistant", "uuid": "o", "session_id": "s", "parent_tool_use_id": null,
            "local_command_run": { "command": command, "args": "" },
            "message": { "id": "x", "model": "<synthetic>", "content": [text("**15k** tokens")] },
        }))
    };
    let mut reader = Reader::default();
    reader.sent("m", "/context", time(1));
    read(&mut reader, &[own("context"), turn_end(&json!({}))]);
    assert_eq!(
        contents(&reader)[..2],
        [
            ItemContent::User("/context".into()),
            ItemContent::Assistant("**15k** tokens".into()),
        ]
    );
    let ItemContent::TurnEnd(end) = contents(&reader)[2].clone() else {
        panic!("{:?}", contents(&reader))
    };
    assert_eq!(end.outcome, Outcome::Done);

    // The choice of a model by its button is told too, though nobody has said anything.
    let before = contents(&reader).len();
    let said = message(json!({
        "type": "user", "uuid": "u", "session_id": "s", "isReplay": true,
        "local_command_run": { "command": "model", "args": "opus" },
        "message": { "content": "<local-command-stdout>Set model to `opus`</local-command-stdout>" },
    }));
    read(&mut reader, &[said]);
    assert_eq!(contents(&reader).len(), before);
}

#[test]
fn the_life_of_a_message_is_a_known_kind() {
    let capture = capture("transcript-lifecycle");
    let mut reader = Reader::default();
    let news =
        json!({ "type": "command_lifecycle", "state": "queued", "session_id": "s" });
    read(&mut reader, &[message(news)]);
    assert_eq!(capture.diagnostics.problems().len(), 0);
}

#[test]
fn an_end_without_a_reason_closes_the_turn() {
    let mut reader = Reader::default();
    reader.sent("u", "Hi", time(0));
    reader.read(&says(
        1,
        "m",
        None,
        &call("t", "Bash", &json!({ "command": "ls" })),
    ));
    reader.close(Some("The process has ended"));
    assert_eq!(tool(&reader, "t").state, ToolState::Stopped);
    let reason = ItemContent::Error("The process has ended".to_string());
    assert_eq!(contents(&reader)[2..], [reason, end(Outcome::Failed)]);
    assert_eq!(reader.close(None), []);
}

/// The result of `Write` with the data that Claude Code adds to it.
fn written(
    second: u64,
    call: &str,
    parent: Option<&str>,
    before: Option<&str>,
    after: &str,
) -> Message {
    let result = result_of(second, call, parent, "It has been updated.", false);
    let mut result = serde_json::to_value(result).unwrap();
    result["tool_use_result"] = json!({
        "type": if before.is_some() { "update" } else { "create" },
        "filePath": format!("/{}", call.split('-').next().unwrap()),
        "content": after, "originalFile": before, "structuredPatch": [],
    });
    message(result)
}

/// The paths at the end of the turn, with the texts before and after.
fn edits(reader: &Reader, end: &str) -> Vec<String> {
    let ItemContent::TurnEnd(end) = content(reader.items(), end) else {
        panic!("{end} is no end");
    };
    let edits = end.edits.iter().map(|edit| {
        let texts = edit.texts.as_ref().map(|it| (&*it.before, &*it.after));
        let lines = edit.lines.map(|it| (it.added, it.removed));
        format!("{} {texts:?} {lines:?}", edit.path.display())
    });
    edits.collect()
}

#[test]
fn a_turn_ends_with_the_files_it_has_changed() {
    let write = |second, id: &str, parent| {
        let path = format!("/{}", id.split('-').next().unwrap());
        says(
            second,
            id,
            parent,
            &call(id, "Write", &json!({ "file_path": path })),
        )
    };
    let task = json!({ "prompt": "Help", "description": "Help" });
    let mut reader = Reader::default();
    reader.sent("u", "Do it", time(0));
    read(
        &mut reader,
        &[
            write(1, "a-1", None),
            written(2, "a-1", None, None, "1\n"),
            write(3, "b-1", None),
            written(4, "b-1", None, Some("1\n"), "2\n"),
            says(5, "agent", None, &call("agent", "Agent", &task)),
            // Another program has formatted the file in the meantime.
            write(6, "a-2", None),
            written(7, "a-2", None, Some("one\n"), "one\ntwo\n"),
            // Put back as it was.
            write(8, "b-2", None),
            written(9, "b-2", None, Some("2\n"), "1\n"),
            // Not allowed, and what a command does is not known.
            write(10, "c-1", None),
            result_of(11, "c-1", None, "No", true),
            says(
                12,
                "sh",
                None,
                &call("sh", "Bash", &json!({ "command": "x > d" })),
            ),
            result_of(13, "sh", None, "", false),
            result_of(14, "agent", None, "It works in the background", false),
        ],
    );
    let own = r#"/a Some(("", "one\ntwo\n")) Some((2, 0))"#;
    reader.read(&turn_end(&json!({})));
    assert_eq!(edits(&reader, "u/end"), [own]);
    assert_eq!(tool(&reader, "c-1").edit, None);

    // The subagent goes on after the end, also when the next turn runs.
    reader.sent("v", "And then?", time(15));
    let inside = Some("agent");
    reader.read(&write(16, "e-1", inside));
    let changed = reader.read(&written(17, "e-1", inside, Some("1\n"), "2\n"));
    assert_eq!(changed, ids(&["agent", "u/end"]));
    let of_agent = r#"/e Some(("1\n", "2\n")) Some((1, 1))"#;
    assert_eq!(edits(&reader, "u/end"), [own, of_agent]);
    reader.read(&turn_end(&json!({ "uuid": "r2" })));
    assert_eq!(edits(&reader, "v/end"), [""; 0]);
}

#[test]
fn what_replaces_a_message_and_what_begins_anew() {
    let mut reader = Reader::default();
    reader.sent("u", "Hi", time(0));
    reader.read(&says(1, "m", None, &text("Half of an")));
    let mut second =
        serde_json::to_value(says(2, "n", None, &text("Whole"))).unwrap();
    second["supersedes"] = json!(["m-1"]);
    reader.read(&message(second));
    let known: Vec<_> = reader.items().iter().map(|it| it.id.as_str()).collect();
    assert_eq!(known, ["u", "n/text-0"]);

    let reset = json!({ "type": "conversation_reset", "new_conversation_id": "c" });
    assert_eq!(reader.read(&message(reset)), ids(&["u", "n/text-0"]));
    assert_eq!(reader.items(), []);
}

#[test]
fn what_is_not_known_is_in_the_log() {
    let capture = capture("transcript-unknown");
    let mut reader = Reader::default();
    let hologram = json!({ "type": "hologram", "data": "x" });
    for _ in 0..3 {
        read(
            &mut reader,
            &[
                message(json!({ "type": "smell", "session_id": "s" })),
                message(json!({ "type": "system", "subtype": "weather" })),
                // A known kind of an unknown shape.
                message(json!({ "type": "assistant", "message": { "content": 5 } })),
                piece(&json!({ "type": "content_block_shrink" })),
                says(1, "m", None, &hologram.clone()),
            ],
        );
    }
    reader.read(&result_of(2, "nobody", None, "x", false));
    reader.read(&says(3, "m", Some("nobody"), &text("x")));
    assert_eq!(reader.items(), []);

    let problems = capture.diagnostics.problems();
    let summaries: Vec<_> = problems.iter().map(|it| it.summary()).collect();
    for kind in [
        "message smell",
        "news weather",
        "message assistant",
        "stream event content_block_shrink",
        "block hologram",
    ] {
        let count = summaries.iter().filter(|it| it.contains(kind)).count();
        assert_eq!(count, 1, "{kind}: {summaries:#?}");
    }
    assert_eq!(problems.len(), 7, "{summaries:#?}");
}

/// The samples have one message of each shape that real conversations had, with the texts replaced.
#[test]
fn every_sample_of_a_real_message_is_read() {
    let capture = capture("transcript-samples");
    let folder =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../claude_agent/tests/samples");
    let mut made = BTreeSet::new();
    for file in ["live.jsonl", "stored.jsonl"] {
        let lines = fs::read_to_string(folder.join(file)).unwrap();
        for line in lines.lines() {
            // All ids in the samples are the same, so each is read into a conversation of its own.
            let mut reader = Reader::default();
            let input = json!({ "command": "text" });
            let caller = json!({
                "type": "assistant", "uuid": "first",
                "message": { "id": "first", "content": [call("text", "Bash", &input)] },
            });
            reader.read(&message(caller));
            let mut sample: Value = serde_json::from_str(line).unwrap();
            sample["uuid"] = json!("sample");
            let sample = message(sample);
            assert!(!matches!(sample, Message::Other(_)), "{line}");
            reader.read(&sample);
            for item in reader.items() {
                made.insert(match &item.content {
                    ItemContent::User(text) => format!("user {text}"),
                    ItemContent::Assistant(text) => format!("claude {text}"),
                    ItemContent::Thinking(text) => format!("thinking {text}"),
                    ItemContent::Tool(tool) => {
                        format!("tool {:?} {:?}", tool.state, tool.output)
                    }
                    ItemContent::Subagent(agent) => {
                        format!("subagent with {}", agent.items.len())
                    }
                    ItemContent::TurnEnd(end) => format!("end {:?}", end.outcome),
                    ItemContent::Error(text) => format!("error {text}"),
                    ItemContent::Stopped => "stopped".to_string(),
                });
            }
        }
    }
    let expected = [
        "claude text",
        "end Done",
        "end Failed",
        "error text",
        // The message with its task.
        "subagent with 0",
        "subagent with 1",
        "thinking text",
        "tool Done Some(\"[image]\\ntext\")",
        "tool Done Some(\"text\")",
        "tool Failed Some(\"text\")",
        "tool Running None",
        "tool Stopped None",
        "user [image]\ntext",
        "user text",
    ];
    assert_eq!(
        made.iter().map(String::as_str).collect::<Vec<_>>(),
        expected
    );
    // The names that are not in the public types are replaced in the samples too.
    for problem in capture.diagnostics.problems() {
        assert!(
            problem.summary().contains("news unknown"),
            "{}",
            problem.summary()
        );
    }
}
