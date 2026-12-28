//! Tests of writing: the completion, the queue, images, and what is kept.

mod common;

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use agent_ui::{
    AgentPanelData, AgentPanelOptions, AgentStore, Draft, EntrySnapshot,
    InputHandle, PromptImage, TurnState, prepare_pixels,
};
use bridge::session::{ContentBlock, StopReason};
use bridge::{Done, Event, RpcError, agent};
use common::*;
use floem::reactive::{RwSignal, Scope, SignalGet, SignalUpdate};
use serde_json::json;

struct Fixture {
    data: AgentPanelData,
    backend: Rc<Recorder>,
    input: RwSignal<String>,
    store: Rc<Store>,
    folder: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        Self::with(Rc::default(), Path::new(CWD))
    }

    /// The panel in the project at `folder` with what `store` has.
    fn with(store: Rc<Store>, folder: &Path) -> Self {
        let scope = Scope::new();
        let backend = recorder();
        let options = AgentPanelOptions {
            store: Some(store.clone()),
            ..AgentPanelOptions::new(folder).immediate()
        };
        let data = AgentPanelData::new(scope, backend.clone(), options);
        let input = scope.create_rw_signal(String::new());
        data.set_input(InputHandle::from_signal(input));
        Self {
            data,
            backend,
            input,
            store,
            folder: folder.to_path_buf(),
        }
    }

    fn ready() -> Self {
        let fixture = Self::new();
        fixture.open();
        fixture
    }

    fn open(&self) {
        let options = agent::Options {
            commands: vec![
                agent::SlashCommand {
                    name: "compact".to_string(),
                    description: "Shorten the conversation".to_string(),
                    argument_hint: Some("[instructions]".to_string()),
                },
                agent::SlashCommand {
                    name: "context".to_string(),
                    description: "Show what fills the context".to_string(),
                    argument_hint: None,
                },
            ],
            ..options()
        };
        self.data.start();
        let opened = opened_with(THREAD, options);
        self.backend.reply::<agent::New>(Ok(opened));
    }

    /// Writes `text` and presses Enter.
    fn enter(&self, text: &str) {
        self.input.set(text.to_string());
        assert!(self.data.on_enter(false));
    }

    /// Ends the turn that runs and returns the text of its prompt.
    fn finish(&self, reason: &str) -> String {
        let prompt = self.backend.reply::<agent::Prompt>(Ok(finished(reason)));
        text(&prompt)
    }

    fn waits(&self, method: &str) -> bool {
        self.backend.waiting().contains(&method)
    }
}

fn text(prompt: &agent::Prompt) -> String {
    let texts = prompt.content.iter().filter_map(ContentBlock::as_text);
    texts.collect()
}

fn image() -> PromptImage {
    PromptImage::new(prepare_pixels(1, 1, vec![255; 4]).unwrap())
}

#[test]
fn messages_wait_for_the_end_of_the_turn_in_their_order() {
    let fixture = Fixture::ready();
    fixture.enter("one");
    fixture.enter("two");
    fixture.enter("three");
    assert_eq!(fixture.input.get(), "");
    assert_eq!(fixture.finish("end_turn"), "one");
    assert_eq!(fixture.finish("end_turn"), "two");
    assert_eq!(fixture.finish("end_turn"), "three");
    assert!(!fixture.waits("agent/prompt"));
}

#[test]
fn the_queue_waits_for_the_user_after_an_error_and_a_cancel() {
    let fixture = Fixture::ready();
    fixture.enter("one");
    fixture.enter("two");
    fixture.enter("three");
    let err = RpcError::new(-32000, "overloaded");
    fixture.backend.reply::<agent::Prompt>(Err(err));
    assert!(!fixture.waits("agent/prompt"));

    // A message goes first and the queue goes on after it.
    fixture.enter("sorry");
    assert_eq!(fixture.finish("end_turn"), "sorry");
    fixture.data.cancel();
    assert_eq!(fixture.finish("cancelled"), "two");
    assert!(!fixture.waits("agent/prompt"));
    fixture.data.send_first_queued_now();
    assert_eq!(fixture.finish("end_turn"), "three");
}

#[test]
fn a_queued_message_sent_now_cancels_the_turn() {
    let fixture = Fixture::ready();
    fixture.enter("one");
    fixture.enter("two");
    fixture.enter("three");
    fixture.data.send_first_queued_now();
    fixture.backend.reply::<agent::Cancel>(Ok(Done {}));
    assert_eq!(fixture.finish("cancelled"), "one");
    assert_eq!(fixture.finish("end_turn"), "two");
    assert_eq!(fixture.finish("end_turn"), "three", "the rest goes on");
}

#[test]
fn a_queued_message_is_written_again() {
    let fixture = Fixture::ready();
    fixture.enter("one");
    fixture.enter("two");
    fixture.enter("three");
    // The arrow up takes the last one back.
    assert!(fixture.data.on_move(false));
    assert_eq!(fixture.input.get(), "three");
    assert!(fixture.data.on_escape(), "it stays as it was");
    assert_eq!(fixture.input.get(), "");
    assert!(!fixture.waits("agent/cancel"));

    assert!(fixture.data.on_move(false));
    fixture.finish("end_turn");
    assert!(!fixture.waits("agent/prompt"), "nothing is sent meanwhile");
    fixture.enter("3");
    assert_eq!(fixture.finish("end_turn"), "two");
    assert_eq!(fixture.finish("end_turn"), "3");

    fixture.enter("four");
    fixture.enter("five");
    assert!(fixture.data.edit_last_queued());
    fixture.enter("");
    fixture.finish("end_turn");
    assert!(!fixture.waits("agent/prompt"), "an empty one is removed");
}

#[test]
fn each_thread_has_its_queue_and_it_goes_on_unseen() {
    let fixture = Fixture::ready();
    fixture.enter("one");
    fixture.enter("two");
    fixture.data.new_thread();
    fixture.data.start();
    fixture.backend.reply::<agent::New>(Ok(opened("s2")));
    assert_eq!(fixture.finish("end_turn"), "one");
    let next = fixture
        .backend
        .reply::<agent::Prompt>(Ok(finished("end_turn")));
    assert_eq!(
        (next.thread.clone(), text(&next)),
        (THREAD.into(), "two".into())
    );
    let shown = fixture.data.active.get();
    assert!(shown.snapshot().is_empty());
}

#[test]
fn the_end_of_the_bridge_holds_the_queue() {
    let fixture = Fixture::ready();
    fixture.enter("one");
    fixture.enter("two");
    fixture.data.handle_event(Event::Exited {
        message: "gone".to_string(),
    });
    fixture
        .backend
        .reply::<agent::Prompt>(Err(connection_closed()));
    assert_eq!(fixture.backend.waiting(), [""; 0]);
    let thread = fixture.data.active.get();
    assert_eq!(thread.turn.get(), TurnState::Idle);
}

#[test]
fn files_are_completed_and_sent_as_links() {
    let folder = std::env::temp_dir().join("agent_ui_compose");
    std::fs::create_dir_all(folder.join("src")).unwrap();
    std::fs::write(folder.join("src/main.rs"), "").unwrap();
    let fixture = Fixture::with(Rc::default(), &folder);
    let files = vec![
        fixture.folder.join("src/main.rs"),
        fixture.folder.join("README.md"),
    ];
    fixture
        .data
        .set_files(Rc::new(move |done| done(files.clone())));
    fixture.open();
    fixture.input.set("read @mai".to_string());
    assert!(fixture.data.on_enter(false));
    assert_eq!(fixture.input.get(), "read @src/main.rs ");
    assert!(!fixture.waits("agent/prompt"), "Enter took the file");

    fixture.input.update(|text| text.push_str("and @s"));
    assert!(fixture.data.on_move(true), "in the suggestions");
    assert!(fixture.data.on_escape(), "hides them");
    assert!(!fixture.data.on_tab());
    assert!(fixture.data.on_enter(false));
    let prompt = fixture
        .backend
        .reply::<agent::Prompt>(Ok(finished("end_turn")));
    let content = json!(prompt.content);
    let uri = format!("file://{}", folder.join("src/main.rs").display());
    assert_eq!(content[0]["text"], "read ");
    assert_eq!(content[1]["type"], "resource_link");
    assert_eq!(content[1]["uri"], uri);
    assert_eq!(content[1]["name"], "src/main.rs");
    assert_eq!(content[2]["text"], " and @s");
    let sent = fixture.data.active.get().snapshot().remove(0);
    let shown = format!("read [@src/main.rs]({uri}) and @s");
    assert_eq!(sent, EntrySnapshot::User(shown));

    // It comes back as it was written.
    assert!(fixture.data.on_move(false));
    assert_eq!(fixture.input.get(), "read @src/main.rs and @s");
}

#[test]
fn commands_are_completed_at_the_start() {
    let fixture = Fixture::ready();
    fixture.input.set("/com".to_string());
    assert!(fixture.data.on_tab());
    assert_eq!(fixture.input.get(), "/compact ");
    fixture.input.set("/context".to_string());
    assert!(fixture.data.on_enter(false));
    assert_eq!(fixture.finish("end_turn"), "/context", "it was complete");
    fixture.input.set("/usr/bin is a folder".to_string());
    assert!(!fixture.data.on_tab());
}

#[test]
fn the_arrows_bring_back_what_was_sent() {
    let fixture = Fixture::ready();
    for text in ["one", "two"] {
        fixture.enter(text);
        fixture.finish("end_turn");
    }
    assert!(!fixture.data.on_move(true));
    assert!(fixture.data.on_move(false));
    assert_eq!(fixture.input.get(), "two");
    assert!(fixture.data.on_move(false));
    assert!(fixture.data.on_move(false), "there is no older one");
    assert_eq!(fixture.input.get(), "one");
    assert!(fixture.data.on_move(true));
    assert_eq!(fixture.input.get(), "two");
    assert!(fixture.data.on_move(true));
    assert_eq!(fixture.input.get(), "");

    fixture.data.on_move(false);
    fixture.input.set("two more".to_string());
    assert!(!fixture.data.on_move(false), "the caret moves in it");
}

#[test]
fn images_go_with_their_message() {
    let fixture = Fixture::ready();
    fixture.data.attach_image(image());
    fixture.enter("");
    let prompt = fixture
        .backend
        .reply::<agent::Prompt>(Ok(finished("end_turn")));
    let content = json!(prompt.content);
    assert_eq!(content.as_array().unwrap().len(), 1);
    assert_eq!(content[0]["type"], "image");
    assert_eq!(content[0]["mimeType"], "image/png");
    fixture.enter("");
    assert!(!fixture.waits("agent/prompt"), "it has gone");
}

#[test]
fn a_file_is_named_at_the_caret() {
    let fixture = Fixture::new();
    fixture.input.set("see".to_string());
    let file = Path::new(CWD).join("src/a b.rs");
    fixture.data.mention(&file, false, Some((3, 9)));
    assert_eq!(fixture.input.get(), "see @\"src/a b.rs#L3-9\" ");
    fixture.data.mention(Path::new(CWD), true, None);
    fixture.data.mention(&file, false, Some((3, 3)));
    assert_eq!(
        fixture.input.get(),
        "see @\"src/a b.rs#L3-9\" @./ @\"src/a b.rs#L3\" "
    );
}

#[test]
fn what_was_not_sent_is_there_after_a_restart() {
    let fixture = Fixture::new();
    fixture.input.set("a new one".to_string());
    let again = Fixture::with(fixture.store.clone(), Path::new(CWD));
    assert_eq!(again.input.get(), "a new one");
    again.open();
    again.enter("one");
    again.enter("two");
    again.input.set("three".to_string());
    assert_eq!(again.store.draft(None), Draft::default(), "it was sent");
    let draft = Draft {
        text: "three".to_string(),
        queue: vec!["two".to_string()],
    };
    assert_eq!(again.store.draft(Some(THREAD)), draft);

    let later = Fixture::with(fixture.store.clone(), Path::new(CWD));
    assert_eq!(later.input.get(), "");
    later.data.open_thread(Path::new(CWD), &THREAD.into());
    later.backend.reply::<agent::Load>(Ok(agent::Opened {
        thread: THREAD.into(),
        options: None,
    }));
    assert_eq!(later.input.get(), "three");
    assert!(!later.waits("agent/prompt"), "the queue waits for the user");
    later.data.send_first_queued_now();
    assert_eq!(later.finish("end_turn"), "two");
}

#[test]
fn a_history_has_its_files_and_images() {
    let fixture = Fixture::ready();
    let block = |content| {
        json!({
            "sessionUpdate": "user_message_chunk", "content": content,
            "_meta": {"messageId": "m1"},
        })
    };
    let text = format!("Look at @{CWD}/a.rs#L2");
    let png = "iVBORw0KGgo=";
    for content in [
        json!({"type": "image", "mimeType": "image/png", "data": png}),
        json!({"type": "text", "text": text}),
    ] {
        fixture.data.handle_event(update(THREAD, block(content)));
    }
    let shown = format!("Look at [@a.rs#L2](file://{CWD}/a.rs#L2)");
    let entries = fixture.data.active.get().snapshot();
    assert_eq!(entries, [EntrySnapshot::User(shown)]);
}

#[test]
fn other_ends_of_a_turn_hold_the_queue_too() {
    let fixture = Fixture::ready();
    fixture.enter("one");
    fixture.enter("two");
    fixture.finish("max_tokens");
    assert!(!fixture.waits("agent/prompt"));
    let last = fixture.data.active.get().snapshot().pop();
    assert_eq!(last, Some(EntrySnapshot::TurnEnd(StopReason::MaxTokens)));
}

#[test]
fn a_new_thread_goes_on_with_what_was_written_in_the_last_one() {
    let fixture = Fixture::ready();
    fixture.input.set("a thought".to_string());
    fixture.data.restore("old".into(), "An old one".to_string());
    assert_eq!(fixture.input.get(), "");
    fixture.data.new_thread();
    assert_eq!(fixture.input.get(), "a thought");
    assert_eq!(fixture.data.active.get().id.get(), Some(THREAD.into()));
}

/// Sends `text` and echoes it, which gives the message the id `id`, and ends the turn.
fn say(fixture: &Fixture, text: &str, id: &str, reason: &str) {
    fixture.enter(text);
    let echo = update(THREAD, said_by_user(id, text));
    fixture.data.handle_event(echo);
    fixture.finish(reason);
}

fn rewound(fixture: &Fixture, thread: &str) -> agent::Rewind {
    let thread = agent::Rewound {
        thread: thread.into(),
    };
    fixture.backend.reply::<agent::Rewind>(Ok(thread))
}

#[test]
fn the_queue_goes_on_after_an_older_message_that_was_written_anew() {
    let fixture = Fixture::ready();
    fixture.enter("one");
    let echo = update(THREAD, said_by_user("m1", "one"));
    fixture.data.handle_event(echo);
    fixture.enter("two");
    fixture.data.cancel();
    fixture.finish("cancelled");
    fixture.input.set("a draft".to_string());

    fixture.data.edit_last_message();
    assert_eq!(fixture.input.get(), "one");
    fixture.data.send_first_queued_now();
    assert!(!fixture.waits("agent/prompt"), "the queue waits");
    fixture.enter("ONE");
    assert_eq!(rewound(&fixture, THREAD).message, "m1");
    assert_eq!(fixture.input.get(), "a draft");
    assert_eq!(fixture.finish("end_turn"), "ONE");
    assert_eq!(fixture.finish("end_turn"), "two");
}

#[test]
fn an_older_message_comes_back_with_its_images_and_files() {
    let fixture = Fixture::ready();
    fixture.data.attach_image(image());
    say(&fixture, "look", "m1", "end_turn");
    fixture.data.attach_image(image());
    fixture.data.edit_last_message();
    assert!(fixture.data.on_escape());
    assert_eq!(fixture.input.get(), "");

    fixture.data.edit_last_message();
    fixture.enter("look again");
    rewound(&fixture, THREAD);
    let prompt = fixture
        .backend
        .reply::<agent::Prompt>(Ok(finished("end_turn")));
    assert_eq!(prompt.content.len(), 2);
    assert_eq!(json!(prompt.content[0])["type"], "image");
    // The image that was attached before is still there for the next one.
    fixture.enter("next");
    let next = fixture.backend.take::<agent::Prompt>().0;
    assert_eq!(next.content.len(), 2);

    let text = format!("read @{CWD}/a.rs#L2");
    let fixture = Fixture::ready();
    let echo = update(THREAD, said_by_user("m1", &text));
    fixture.data.handle_event(echo);
    fixture.data.edit_last_message();
    assert_eq!(fixture.input.get(), "read @a.rs#L2");
}

#[test]
fn a_queued_message_and_an_older_one_are_not_written_at_once() {
    let fixture = Fixture::ready();
    fixture.enter("one");
    let echo = update(THREAD, said_by_user("m1", "one"));
    fixture.data.handle_event(echo);
    fixture.enter("two");
    fixture.data.cancel();
    fixture.finish("cancelled");

    assert!(fixture.data.edit_last_queued());
    assert_eq!(fixture.input.get(), "two");
    fixture.data.edit_last_message();
    assert_eq!(fixture.input.get(), "one");
    assert!(fixture.data.edit_last_queued(), "it went back to the queue");
    assert_eq!(fixture.input.get(), "two");
    assert!(fixture.data.on_escape());
    assert_eq!(fixture.input.get(), "");
}

#[test]
fn the_agent_of_the_thread_an_edit_has_made_is_told_the_choices() {
    let fixture = Fixture::ready();
    fixture.data.choose(agent_ui::Setting::Mode, "plan");
    let options = agent::Options {
        mode: "plan".to_string(),
        ..options()
    };
    let configured = || {
        Ok(agent::Configured {
            options: options.clone(),
        })
    };
    fixture.backend.reply::<agent::Configure>(configured());
    say(&fixture, "one", "m1", "end_turn");
    fixture.data.edit_last_message();
    fixture.enter("ONE");
    rewound(&fixture, "s2");
    assert!(!fixture.waits("agent/prompt"));
    let told = fixture.backend.reply::<agent::Configure>(configured());
    assert_eq!((told.thread, told.mode), ("s2".into(), Some("plan".into())));
    assert_eq!(fixture.finish("end_turn"), "ONE");
}
