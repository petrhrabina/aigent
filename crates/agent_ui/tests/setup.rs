//! Tests of what a thread runs with: the mode, the model, the effort, the account and its use.

mod common;

use std::{cell::RefCell, path::Path, rc::Rc};

use agent_ui::{
    AgentPanelData, AgentPanelOptions, AgentStore, EntrySnapshot, InputHandle,
    Picker, Setting, ThreadPhase, TurnState,
};
use bridge::{Done, Event, RpcError, agent};
use common::*;
use floem::reactive::{RwSignal, Scope, SignalGet, SignalUpdate};
use serde_json::json;

#[derive(Debug, Default)]
struct Store(RefCell<Option<String>>);

impl AgentStore for Store {
    fn profile(&self) -> Option<String> {
        self.0.borrow().clone()
    }

    fn save_profile(&self, id: &str) {
        *self.0.borrow_mut() = Some(id.to_string());
    }
}

struct Fixture {
    data: AgentPanelData,
    backend: Rc<Recorder>,
    input: RwSignal<String>,
    store: Rc<Store>,
}

impl Fixture {
    /// The panel over a bridge with the accounts `profiles`, of which `stored` was chosen.
    fn new(profiles: &[&'static str], stored: Option<&str>) -> Self {
        let scope = Scope::new();
        let backend = recorder();
        *backend.profiles.borrow_mut() = profiles.to_vec();
        let store = Rc::new(Store(RefCell::new(stored.map(str::to_string))));
        let options = AgentPanelOptions {
            store: Some(store.clone()),
            ..AgentPanelOptions::new(CWD).immediate()
        };
        let data = AgentPanelData::new(scope, backend.clone(), options);
        let input = scope.create_rw_signal(String::new());
        data.set_input(InputHandle::from_signal(input));
        Self {
            data,
            backend,
            input,
            store,
        }
    }

    fn ready() -> Self {
        let fixture = Self::new(&["home"], None);
        fixture.open(THREAD);
        fixture
    }

    fn open(&self, id: &str) -> agent::New {
        self.data.start();
        self.opened(id)
    }

    fn opened(&self, id: &str) -> agent::New {
        let opened = opened_with(id, many_options());
        self.backend.reply::<agent::New>(Ok(opened))
    }

    /// Opens the stored thread `id`, whose agent is not started by that.
    fn read(&self, id: &str) {
        self.data.open_thread(Path::new(CWD), &id.into());
        self.backend.reply::<agent::Load>(Ok(agent::Opened {
            thread: id.into(),
            options: None,
        }));
    }

    fn options(&self) -> agent::Options {
        self.data.active.get().options.get().expect("options")
    }

    /// Answers the oldest `agent/configure` as the bridge does.
    fn configured(&self) -> agent::Configure {
        let (configure, done) = self.backend.take::<agent::Configure>();
        let mut options = many_options();
        if let Some(mode) = &configure.mode {
            options.mode.clone_from(mode);
        }
        if let Some(model) = &configure.model {
            options.model.clone_from(model);
        }
        if let Some(effort) = &configure.effort {
            options.effort = Some(effort.clone());
        }
        done(Ok(json!(agent::Configured { options })));
        configure
    }

    fn errors(&self) -> Vec<String> {
        let entries = self.data.active.get().snapshot().into_iter();
        entries
            .filter_map(|entry| match entry {
                EntrySnapshot::Error(message) => Some(message),
                _ => None,
            })
            .collect()
    }

    fn waits(&self, method: &str) -> bool {
        self.backend.waiting().contains(&method)
    }
}

fn configure(
    thread: &str,
    mode: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
) -> agent::Configure {
    agent::Configure {
        thread: thread.into(),
        mode: mode.map(str::to_string),
        model: model.map(str::to_string),
        effort: effort.map(str::to_string),
    }
}

#[test]
fn a_choice_is_told_at_once_also_while_a_turn_runs() {
    let fixture = Fixture::ready();
    assert!(fixture.data.send("hello"));
    fixture.data.choose(Setting::Mode, "plan");
    let asked = fixture.configured();
    assert_eq!(asked, configure(THREAD, Some("plan"), None, None));
    assert_eq!(fixture.options().mode, "plan");

    fixture.data.choose(Setting::Mode, "plan");
    assert!(!fixture.waits("agent/configure"), "it runs with that");
}

#[test]
fn the_choices_are_used_from_the_keyboard() {
    let fixture = Fixture::ready();
    fixture.data.toggle_picker(Picker::Setting(Setting::Model));
    assert!(fixture.data.on_move(true));
    assert!(fixture.data.on_enter(false));
    let asked = fixture.configured();
    assert_eq!(asked, configure(THREAD, None, Some("haiku"), None));

    // Up from the first is the last one.
    fixture.data.toggle_picker(Picker::Setting(Setting::Effort));
    assert!(fixture.data.on_move(false));
    assert!(fixture.data.on_move(false));
    assert!(fixture.data.on_move(false));
    assert!(fixture.data.on_escape(), "closes them");
    assert!(!fixture.data.on_move(true), "the arrows are the message's");
    assert!(!fixture.waits("agent/configure"));

    fixture.data.toggle_picker(Picker::Setting(Setting::Mode));
    assert!(!fixture.data.on_text("a"), "a letter is written");
    assert!(!fixture.data.on_escape(), "and has closed them");
}

#[test]
fn a_refused_choice_is_told_and_forgotten() {
    let fixture = Fixture::ready();
    fixture.data.choose(Setting::Model, "haiku");
    let refused = RpcError::new(-32602, "Unknown model haiku");
    fixture.backend.reply::<agent::Configure>(Err(refused));
    assert_eq!(
        fixture.errors(),
        ["What the thread runs with was not changed: Unknown model haiku"]
    );
    fixture.data.send("hello");
    let prompt = fixture.backend.take::<agent::Prompt>().0;
    assert_eq!(prompt.thread, THREAD.into(), "nothing is told again");
}

#[test]
fn a_new_thread_starts_with_what_was_chosen_before() {
    let fixture = Fixture::ready();
    fixture.data.send("hello");
    fixture.data.new_thread();
    // The options are those of the first thread.
    fixture.data.choose(Setting::Model, "haiku");
    assert!(!fixture.waits("agent/configure"));
    fixture.data.start();
    // It was asked for already, so this one is told when it is open.
    fixture.data.choose(Setting::Mode, "plan");
    let new = fixture.opened("s2");
    assert_eq!(new.model.as_deref(), Some("haiku"));
    assert_eq!(new.mode, None);
    let asked = fixture.configured();
    assert_eq!(asked, configure("s2", Some("plan"), None, None));
}

#[test]
fn a_read_thread_offers_what_another_one_had_and_is_told_before_its_message() {
    let fixture = Fixture::ready();
    fixture.read("old");
    fixture.data.toggle_picker(Picker::Setting(Setting::Mode));
    assert!(!fixture.waits("agent/configure"), "they are known");
    fixture.data.on_move(true);
    fixture.data.on_enter(false);
    assert!(!fixture.waits("agent/configure"), "its agent does not run");

    fixture.data.send("go on");
    assert!(!fixture.waits("agent/prompt"));
    let asked = fixture.configured();
    assert_eq!(asked, configure("old", Some("plan"), None, None));
    let prompt = fixture.backend.take::<agent::Prompt>().0;
    assert_eq!(prompt.thread, "old".into());
}

#[test]
fn the_choices_nobody_knows_start_the_agent() {
    let fixture = Fixture::new(&["home"], None);
    fixture.read("old");
    fixture.data.toggle_picker(Picker::Setting(Setting::Model));
    let asked = fixture.configured();
    assert_eq!(asked, configure("old", None, None, None));
    assert_eq!(fixture.options().model, "opus");
    fixture.data.on_move(true);
    fixture.data.on_enter(false);
    assert_eq!(fixture.configured().model.as_deref(), Some("haiku"));
}

#[test]
fn a_message_is_not_sent_when_its_mode_is_refused() {
    let fixture = Fixture::ready();
    fixture.read("old");
    fixture.data.choose(Setting::Mode, "plan");
    fixture.data.send("go on");
    let refused = RpcError::new(-32000, "no such mode");
    fixture.backend.reply::<agent::Configure>(Err(refused));
    assert!(!fixture.waits("agent/prompt"));
    assert_eq!(fixture.errors(), ["The message was not sent: no such mode"]);
    let thread = fixture.data.active.get();
    assert_eq!(thread.turn.get(), TurnState::Idle);
    fixture.data.send("again");
    assert!(fixture.waits("agent/prompt"));
}

#[test]
fn a_message_that_is_cancelled_before_its_agent_runs_is_not_sent() {
    let fixture = Fixture::ready();
    fixture.read("old");
    fixture.data.choose(Setting::Mode, "plan");
    fixture.data.send("go on");
    fixture.data.cancel();
    fixture.backend.reply::<agent::Cancel>(Ok(Done {}));
    fixture.configured();
    assert!(!fixture.waits("agent/prompt"));
    let thread = fixture.data.active.get();
    assert_eq!(thread.turn.get(), TurnState::Idle);
}

#[test]
fn a_new_agent_is_told_what_was_chosen_for_the_one_that_ended() {
    let fixture = Fixture::ready();
    fixture.data.send("hello");
    fixture.data.choose(Setting::Mode, "plan");
    fixture.data.choose(Setting::Model, "haiku");
    fixture.configured();
    fixture.configured();
    // The approval of a plan has changed the mode since.
    fixture.data.handle_event(told(
        "agent/options",
        json!({"thread": THREAD, "options": agent::Options {
            model: "haiku".to_string(),
            ..many_options()
        }}),
    ));
    fixture.data.handle_event(Event::Exited {
        message: "gone".to_string(),
    });
    fixture
        .backend
        .reply::<agent::Prompt>(Err(connection_closed()));
    fixture.data.send("again");
    fixture.backend.reply::<agent::Load>(Ok(agent::Opened {
        thread: THREAD.into(),
        options: None,
    }));
    let asked = fixture.configured();
    let again = configure(THREAD, Some("default"), Some("haiku"), None);
    assert_eq!(asked, again);
    assert!(fixture.waits("agent/prompt"));
}

#[test]
fn a_thread_the_bridge_forgot_is_opened_by_a_message_with_the_choice() {
    let fixture = Fixture::ready();
    fixture.data.send("hello");
    fixture
        .backend
        .reply::<agent::Prompt>(Ok(finished("end_turn")));
    fixture.data.choose(Setting::Mode, "plan");
    let gone = RpcError::new(-32001, "This thread is not open");
    fixture.backend.reply::<agent::Configure>(Err(gone));
    assert_eq!(fixture.errors(), [""; 0]);
    let thread = fixture.data.active.get();
    assert_eq!(thread.phase.get(), ThreadPhase::Stored);
    fixture.data.send("again");
    fixture.backend.reply::<agent::Load>(Ok(agent::Opened {
        thread: THREAD.into(),
        options: None,
    }));
    assert_eq!(fixture.configured().mode.as_deref(), Some("plan"));
    assert!(fixture.waits("agent/prompt"));
}

#[test]
fn a_new_thread_has_the_account_that_was_chosen_last() {
    let fixture = Fixture::new(&["home", "work"], None);
    assert_eq!(fixture.open("s1").profile, None);
    fixture.input.set("a draft".to_string());
    fixture.data.new_thread_of("work");
    let new = fixture.open("s2");
    assert_eq!(new.profile.as_deref(), Some("work"));
    assert_eq!(fixture.input.get(), "a draft", "it goes with the user");
    let close = fixture.backend.reply::<agent::Close>(Ok(Done {}));
    assert_eq!(close.thread, "s1".into(), "nothing was said in it");
    assert_eq!(fixture.store.profile().as_deref(), Some("work"));

    fixture.data.send("hello");
    fixture.data.new_thread();
    assert_eq!(fixture.open("s3").profile.as_deref(), Some("work"));

    let later = Fixture::new(&["home", "work"], Some("work"));
    assert_eq!(later.open("s1").profile.as_deref(), Some("work"));
}

#[test]
fn an_account_that_is_gone_is_not_used() {
    let fixture = Fixture::new(&["home"], Some("work"));
    assert_eq!(fixture.open("s1").profile, None);
}

#[test]
fn the_use_of_an_account_is_asked_for_only_while_an_agent_runs() {
    let fixture = Fixture::new(&["home", "work"], None);
    *fixture.backend.windows.borrow_mut() = Some(Vec::new());
    let used = |fixture: &Fixture| fixture.backend.used.take();
    fixture.read("old");
    assert_eq!(used(&fixture), [], "it would start one");
    fixture.data.send("go on");
    fixture
        .backend
        .reply::<agent::Prompt>(Ok(finished("end_turn")));
    assert_eq!(used(&fixture), []);
    fixture.data.new_thread();
    fixture.open("s2");
    assert_eq!(used(&fixture), [Some("home".to_string())]);
    fixture.data.send("hello");
    fixture
        .backend
        .reply::<agent::Prompt>(Ok(finished("end_turn")));
    assert_eq!(used(&fixture), [], "it was asked for a moment ago");
    fixture.data.new_thread_of("work");
    fixture.open("s3");
    assert_eq!(used(&fixture), [Some("work".to_string())]);
}

#[test]
fn a_restored_thread_learns_its_account_from_the_list() {
    let fixture = Fixture::new(&["home", "work"], None);
    *fixture.backend.windows.borrow_mut() = Some(Vec::new());
    fixture.data.restore("old".into(), "An old one".to_string());
    fixture.data.start();
    fixture
        .backend
        .reply::<agent::Load>(Ok(opened_with("old", many_options())));
    let used = || fixture.backend.used.take();
    assert_eq!(used(), [], "nobody knows whose it is");
    let thread = agent::Thread {
        profile: Some("work".to_string()),
        ..listed("old", "An old one", "2026-07-01T09:30:00.000Z")
    };
    let list = agent::ThreadList {
        threads: vec![thread],
        next_cursor: None,
    };
    fixture.backend.reply::<agent::Threads>(Ok(list));
    assert_eq!(used(), [Some("work".to_string())]);
}
