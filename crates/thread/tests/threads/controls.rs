//! What one steers Claude by: the model, the effort and the mode, the answers to what it asks, the context
//! and the queue. The stand-in tells what it got.

use ::thread::{
    ChatOption, ChatOptions, Choice, ContextUse, Grant, Hold, Mode, Question,
    Queued, SystemText, begins_anew,
};
use serde_json::Value;

use super::*;

/// What Claude Code says about its models.
fn about(models: &[(&str, &[&str])]) -> String {
    let models = models.iter().map(|(value, efforts)| {
        json!({
            "value": value, "displayName": value.to_uppercase(), "description": "Good",
            "supportedEffortLevels": efforts, "supportsAutoMode": *value == "opus",
            "resolvedModel": format!("claude-{value}"),
        })
    });
    json!({ "models": models.collect::<Vec<_>>() }).to_string()
}

fn settings(world: &World, models: &[(&str, &[&str])]) -> ClaudeSettings {
    let mut settings = world.settings();
    settings
        .env
        .push(("STAND_IN_ABOUT".into(), about(models).into()));
    settings
}

const LEVELS: &[&str] = &["low", "high"];

impl Test {
    fn choose(&self, id: &ThreadId, option: &ChatOption) {
        self.home.talks.choose(id, option).unwrap();
    }

    fn options(&self, id: &ThreadId) -> ChatOptions {
        self.chat(id).options
    }

    /// The last answer of the stand-in to the message.
    fn told(&self, id: &ThreadId, text: &str) -> String {
        self.ask(id, text);
        self.last_answer(id)
    }

    fn last_answer(&self, id: &ThreadId) -> String {
        let said = self.said(id);
        let mut answers = said.iter().rev();
        let last = answers.find_map(|it| it.strip_prefix("claude: "));
        last.unwrap().to_string()
    }

    /// The stand-in asks for all of these at once.
    fn ask_for(&self, id: &ThreadId, requests: &Value) -> Vec<Request> {
        let count = requests.as_array().unwrap().len();
        self.send(id, &format!("ask {requests}"));
        self.wait(id, |it| it.chat.as_ref().unwrap().requests.len() == count);
        self.chat(id).requests
    }

    /// What Claude Code got as the answer to its only question.
    fn decided(
        &self,
        id: &ThreadId,
        request: &Request,
        decision: &Decision,
    ) -> Value {
        self.decide(id, request, decision);
        let decisions: Value = serde_json::from_str(&self.last_answer(id)).unwrap();
        decisions[0].clone()
    }

    fn queue(&self, id: &ThreadId) -> Vec<String> {
        let queue = self.chat(id).queue;
        queue.messages.into_iter().map(|it| it.text).collect()
    }

    fn queued(&self, id: &ThreadId, text: &str) -> u64 {
        let messages = self.chat(id).queue.messages;
        messages.iter().find(|it| it.text == text).unwrap().id
    }

    fn users(&self, id: &ThreadId) -> Vec<String> {
        let said = self.said(id).into_iter();
        said.filter_map(|it| it.strip_prefix("user: ").map(str::to_string))
            .collect()
    }
}

fn model(value: &str) -> ChatOption {
    ChatOption::Model(Some(value.to_string()))
}

fn effort(level: &str) -> ChatOption {
    ChatOption::Effort(Some(level.to_string()))
}

#[test]
fn a_model_and_an_effort_are_told_to_claude_and_kept() {
    let world = World::new();
    let models: &[(&str, &[&str])] =
        &[("default", LEVELS), ("opus", LEVELS), ("haiku", &[])];
    let open = || world.open_with(settings(&world, models));
    let test = open();
    let id = test.create();
    assert_eq!(test.options(&id), ChatOptions::default());
    assert!(test.chat(&id).models.is_empty(), "nobody has told yet");
    // Chosen before Claude runs, it is told at the start.
    test.choose(&id, &effort("high"));
    assert_eq!(world.claude.starts(), [] as [u32; 0]);
    assert_eq!(test.told(&id, "flag effort"), "high");
    let known = test.chat(&id).models;
    let known: Vec<_> = known
        .iter()
        .map(|it| {
            (
                it.value.as_str(),
                it.name.as_str(),
                it.efforts.len(),
                it.has_auto,
            )
        })
        .collect();
    assert_eq!(
        known,
        [
            ("default", "DEFAULT", 2, false),
            ("opus", "OPUS", 2, true),
            ("haiku", "HAIKU", 0, false)
        ]
    );

    // Also in the middle of a turn, the stand-in tells the last thing it was told.
    test.send(&id, "write one");
    test.wait(&id, |it| it.thread.status == ThreadStatus::Working);
    test.choose(&id, &model("opus"));
    test.home.talks.stop(&id).unwrap();
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    assert_eq!(test.options(&id).effort.as_deref(), Some("high"));
    test.choose(&id, &effort("low"));
    assert!(test.told(&id, "control").contains(r#""effortLevel":"low""#));
    test.choose(&id, &ChatOption::Effort(None));
    assert!(test.told(&id, "control").contains(r#""effortLevel":null"#));
    test.choose(&id, &effort("low"));
    // This one has no efforts, so the effort goes back to its own.
    test.choose(&id, &model("haiku"));
    let expected = ChatOptions {
        model: Some("haiku".into()),
        ..ChatOptions::default()
    };
    assert_eq!(test.options(&id), expected);
    let told = test.told(&id, "control");
    assert!(told.contains(r#""effortLevel":null"#), "{told}");
    // What Claude refuses is not chosen.
    let error = refusal(test.home.talks.choose(&id, &model("refused")));
    assert!(
        error.to_string().contains("The model is not known"),
        "{error}"
    );
    assert_eq!(test.options(&id), expected);
    assert_eq!(world.claude.starts().len(), 1);

    // A new thread begins with it, the older one keeps its own.
    test.choose(&id, &model("opus"));
    test.choose(&id, &effort("low"));
    let other = test.create();
    assert_ne!(other, id);
    assert_eq!(test.options(&other), test.options(&id));
    test.choose(&other, &model("haiku"));
    test.ask(&other, "echo hi");
    test.home.talks.keep_draft(&other, "more").unwrap();
    test.home.talks.keep_draft(&id, "more").unwrap();
    drop(test);

    let test = open();
    test.list();
    assert_eq!(test.options(&other).model.as_deref(), Some("haiku"));
    assert_eq!(test.options(&id).model.as_deref(), Some("opus"));
    assert_eq!(test.chat(&id).models.len(), 3, "known without a start");
    assert_eq!(test.told(&id, "flag model"), "opus");
    assert_eq!(test.told(&id, "flag effort"), "low");
    // The default one is no name to Claude.
    test.choose(&other, &model("default"));
    assert_eq!(test.options(&other).model, None);
    assert_eq!(test.told(&other, "flag model"), "undefined");
}

#[test]
fn a_model_that_is_no_longer_there_gives_way_to_the_default_one() {
    let world = World::new();
    let old: &[(&str, &[&str])] = &[("default", LEVELS), ("opus", LEVELS)];
    let test = world.open_with(settings(&world, old));
    let id = test.create();
    test.home.talks.start(&id).unwrap();
    test.choose(&id, &model("opus"));
    test.home.talks.keep_draft(&id, "kept").unwrap();
    drop(test);

    let new: &[(&str, &[&str])] = &[("default", LEVELS), ("fable", LEVELS)];
    let test = world.open_with(settings(&world, new));
    test.list();
    assert_eq!(test.told(&id, "echo hi"), "hi");
    let chat = test.chat(&id);
    assert_eq!(chat.options.model, None);
    let values: Vec<_> = chat.models.iter().map(|it| it.value.as_str()).collect();
    assert_eq!(values, ["default", "fable"]);
    // The next message was sent, so the note has gone. The next new thread does not try the model.
    assert_eq!(chat.note, None);
    assert_eq!(test.options(&test.create()).model, None);
}

#[test]
fn the_user_is_told_that_the_model_has_gone() {
    let world = World::new();
    let test = world.open_with(settings(&world, &[("opus", LEVELS)]));
    let id = test.create();
    test.home.talks.start(&id).unwrap();
    test.choose(&id, &model("opus"));
    test.home.talks.keep_draft(&id, "kept").unwrap();
    drop(test);
    let test = world.open_with(settings(&world, &[("fable", LEVELS)]));
    test.list();
    test.home.talks.watch(Some(&id));
    test.home.talks.start(&id).unwrap();
    let note = test.chat(&id).note.unwrap();
    assert!(note.contains("OPUS is no longer offered"), "{note}");
}

/// An empty text is what the preset does not name.
fn preset(
    name: &str,
    model: &str,
    effort: &str,
    mode: &str,
    system: &str,
) -> Preset {
    let given = |text: &str| Some(text.to_string()).filter(|it| !it.is_empty());
    Preset {
        name: name.into(),
        model: given(model),
        effort: given(effort),
        mode: given(mode),
        system: given(system).map(SystemText::new),
    }
}

#[test]
fn a_new_thread_starts_with_the_default_preset() {
    let world = World::new();
    let models: &[(&str, &[&str])] = &[("default", LEVELS), ("opus", LEVELS)];
    let test = world.open_with(settings(&world, models));
    let older = test.create();
    test.choose(&older, &effort("low"));
    test.ask(&older, "echo hi");
    let kept = test.options(&older);

    let daily = preset("Daily", "opus", "", "plan", "Be brief.");
    let id = test.create_with(Some(&daily));
    let expected = ChatOptions {
        mode: Mode::Plan,
        model: Some("opus".into()),
        // The preset says nothing of it, so it is the last one.
        effort: Some("low".into()),
        system: Some(SystemText::new("Be brief.")),
    };
    assert_eq!(test.options(&id), expected);
    // The same one is given until something is written to it, and then it has the preset of that time.
    test.home.talks.start(&id).unwrap();
    assert_eq!(test.create_with(Some(&daily)), id);
    test.choose(&id, &effort("high"));
    assert_eq!(test.create_with(Some(&daily)), id);
    assert_eq!(test.options(&id).effort.as_deref(), Some("high"));
    let other = preset("Other", "", "low", "acceptEdits", "");
    assert_eq!(test.create_with(Some(&other)), id);
    assert_eq!(test.options(&id).system, None);
    assert_eq!(test.options(&id).mode, Mode::AcceptEdits);
    assert_eq!(test.create_with(Some(&daily)), id);
    assert_eq!(test.told(&id, "flag permission-mode"), "plan");
    assert_eq!(test.told(&id, "flag model"), "opus");

    // Without a preset a new one asks, and the one that was there before has not changed.
    let plain = test.create();
    assert_eq!(test.options(&plain).mode, Mode::Ask);
    assert_eq!(test.options(&plain).system, None);
    assert_eq!(test.options(&older), kept);
}

#[test]
fn a_preset_is_chosen_at_once_and_what_is_not_offered_is_told() {
    let world = World::new();
    let models: &[(&str, &[&str])] =
        &[("default", LEVELS), ("opus", LEVELS), ("haiku", &[])];
    let test = world.open_with(settings(&world, models));
    let id = test.create();
    test.ask(&id, "echo hi");
    let apply = |preset: &Preset| {
        test.home.talks.apply(&id, preset).unwrap();
        let chat = test.chat(&id);
        (chat.options, chat.note)
    };
    let (options, note) = apply(&preset("All", "opus", "high", "auto", "Brief."));
    let all = ChatOptions {
        mode: Mode::Auto,
        model: Some("opus".into()),
        effort: Some("high".into()),
        // It has begun without the text, and Claude Code cannot take it any more.
        system: None,
    };
    assert_eq!((options, note), (all.clone(), None));
    assert_eq!(world.claude.starts().len(), 1);

    // Only what it names is changed.
    let (options, _) = apply(&preset("Mode", "", "", "plan", ""));
    let planned = ChatOptions {
        mode: Mode::Plan,
        ..all
    };
    assert_eq!(options, planned);

    // The stand-in, as Claude Code, would take any of these names.
    let (options, note) = apply(&preset("New", "fable", "ultra", "default", ""));
    let asks = ChatOptions {
        mode: Mode::Ask,
        ..planned
    };
    assert_eq!(options, asks);
    assert_eq!(
        note.unwrap(),
        "Claude did not take the model: it does not offer fable. \
         Claude did not take the effort: OPUS does not have ultra"
    );
    let (options, note) = apply(&preset("Auto", "haiku", "", "auto", ""));
    assert_eq!(options.model.as_deref(), Some("haiku"));
    assert_eq!((options.effort, options.mode), (None, Mode::Ask));
    assert_eq!(
        note.unwrap(),
        "Claude did not take the mode: HAIKU does not have it"
    );
    // Also the whole name of a model, which is kept as Claude Code has it in its list.
    let (options, _) = apply(&preset("Whole", "claude-opus", "", "", ""));
    assert_eq!(options.model.as_deref(), Some("opus"));

    // In the middle of a turn, as the menus do it.
    test.send(&id, "write one");
    test.wait(&id, |it| it.thread.status == ThreadStatus::Working);
    let (options, _) = apply(&preset("Low", "opus", "low", "", ""));
    assert_eq!(options.effort.as_deref(), Some("low"));
    test.home.talks.stop(&id).unwrap();
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
}

#[test]
fn a_preset_from_before_the_start_is_told_when_claude_starts() {
    let world = World::new();
    let models: &[(&str, &[&str])] = &[("default", LEVELS), ("opus", LEVELS)];
    let test = world.open_with(settings(&world, models));
    let id = test.create();
    // Nobody knows yet what there is, so all is kept.
    let wrong = preset("Wrong", "fable", "ultra", "plan", "Brief.");
    test.home.talks.apply(&id, &wrong).unwrap();
    let chat = test.chat(&id);
    assert_eq!(chat.options.model.as_deref(), Some("fable"));
    assert_eq!(chat.options.effort.as_deref(), Some("ultra"));
    assert_eq!(chat.note, None);
    test.home.talks.start(&id).unwrap();
    let chat = test.chat(&id);
    assert_eq!((chat.options.model, chat.options.effort), (None, None));
    assert_eq!(chat.options.mode, Mode::Plan);
    assert_eq!(
        chat.note.unwrap(),
        "The model fable is not offered, Claude uses the default one. \
         Claude did not take the effort: DEFAULT does not have ultra"
    );
}

#[test]
fn the_text_of_a_preset_is_of_the_thread_that_begins_with_it() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    test.home.talks.start(&id).unwrap();
    // Claude runs and nothing was said, so it starts again with the text, and is ready then.
    let daily = preset("Daily", "", "", "", "Be brief.");
    test.home.talks.apply(&id, &daily).unwrap();
    assert_eq!(world.claude.starts().len(), 2);
    assert_eq!(test.chat(&id).claude, ClaudeState::Ready);
    test.home.talks.apply(&id, &daily).unwrap();
    assert_eq!(world.claude.starts().len(), 2, "it is the same text");
    test.ask(&id, "echo hi");
    let other = preset("Other", "", "", "plan", "Be wordy.");
    test.home.talks.apply(&id, &other).unwrap();
    let options = test.options(&id);
    assert_eq!(options.system, daily.system);
    assert_eq!(options.mode, Mode::Plan);
    assert_eq!(world.claude.starts().len(), 2);
    test.home.talks.keep_draft(&id, "kept").unwrap();
    drop(test);

    let test = world.open();
    test.list();
    assert_eq!(test.options(&id), options);
    assert_eq!(test.told(&id, "flag permission-mode"), "plan");
}

#[test]
fn a_thread_that_does_not_start_keeps_its_preset() {
    let world = World::new();
    let mut missing = world.settings();
    missing.program = Some(world.cwd().join("nothing"));
    let test = world.open_with(missing);
    let daily = preset("Daily", "opus", "high", "plan", "Be brief.");
    let id = test.create_with(Some(&daily));
    test.home.talks.start(&id).unwrap_err();
    let options = test.options(&id);
    assert_eq!(options.model.as_deref(), Some("opus"));
    assert_eq!(options.system, daily.system);
    test.home.talks.keep_draft(&id, "kept").unwrap();
    drop(test);
    let test = world.open();
    test.list();
    assert_eq!(test.options(&id), options);
}

#[test]
fn a_mode_is_kept_for_its_thread_and_follows_claude() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    test.choose(&id, &ChatOption::Mode(Mode::Plan));
    assert_eq!(test.told(&id, "flag permission-mode"), "plan");
    // The user has said yes to the plan, so Claude ends the mode by itself.
    let plan = json!([{ "tool_name": "ExitPlanMode", "input": { "plan": "1. **Do** it\n" } }]);
    let request = test.ask_for(&id, &plan).remove(0);
    assert_eq!(request.kind, RequestKind::Plan("1. **Do** it".into()));
    let decision = test.decided(&id, &request, &Decision::Deny("Shorter".into()));
    assert_eq!(decision["message"], "Shorter");
    assert_eq!(test.options(&id).mode, Mode::Plan);
    let request = test.ask_for(&id, &plan).remove(0);
    let decision = test.decided(&id, &request, &Decision::Allow);
    assert_eq!(decision["behavior"], "allow");
    assert_eq!(test.options(&id).mode, Mode::Ask);

    test.choose(&id, &ChatOption::Mode(Mode::AcceptEdits));
    assert!(test.told(&id, "control").contains("acceptEdits"));
    let never = ChatOption::Mode(Mode::Bypass);
    refusal(test.home.talks.choose(&id, &never));
    // What was allowed here was not allowed in another thread.
    assert_eq!(test.options(&test.create()).mode, Mode::Ask);
    test.home.talks.keep_draft(&id, "kept").unwrap();
    drop(test);
    let test = world.open();
    test.list();
    assert_eq!(test.told(&id, "flag permission-mode"), "acceptEdits");
}

/// The settings of an organization can forbid it.
#[test]
fn the_user_is_told_that_claude_works_in_another_mode() {
    let world = World::new();
    let about = json!({ "current_permission_mode": "default" });
    let mut settings = world.settings();
    let about = about.to_string().into();
    settings.env.push(("STAND_IN_ABOUT".into(), about));
    let test = world.open_with(settings);
    let id = test.create();
    test.home.talks.start(&id).unwrap();
    assert_eq!(test.chat(&id).note, None, "it is the one that was chosen");
    test.ask(&id, "echo hi");

    let id = test.create();
    test.choose(&id, &ChatOption::Mode(Mode::Plan));
    test.home.talks.start(&id).unwrap();
    let note = "Claude did not take the mode Plan, it works in Ask";
    assert_eq!(test.chat(&id).note.as_deref(), Some(note));
    assert_eq!(test.options(&id).mode, Mode::Ask);
}

#[test]
fn a_yes_for_good_says_what_it_allows_and_holds_as_long() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    let suggestions = json!([
        { "type": "addRules", "behavior": "allow", "destination": "localSettings",
          "rules": [{ "toolName": "Bash", "ruleContent": "touch b *" }, { "toolName": "WebFetch" }] },
        { "type": "addDirectories", "destination": "session", "directories": ["/tmp"] },
        { "type": "setMode", "destination": "session", "mode": "acceptEdits" },
        { "type": "castSpell", "destination": "userSettings" },
    ]);
    let asked = json!([{
        "tool_name": "Bash",
        "input": { "command": "touch /tmp/b", "description": "Make b", "run_in_background": true },
        "description": "touch /tmp/b", "blocked_path": "/tmp/b", "permission_suggestions": suggestions,
    }]);
    let request = test.ask_for(&id, &asked).remove(0);
    let permission = permission(&request);
    assert_eq!(permission.input, "touch /tmp/b");
    assert_eq!(permission.purpose.as_deref(), Some("Make b"));
    assert!(!permission.needs_care);
    assert_eq!(
        permission.warnings,
        [
            "It is outside of the workspace: /tmp/b",
            "The command keeps running in the background"
        ]
    );
    let grants: Vec<_> = permission
        .grants
        .iter()
        .map(|Grant { what, place }| (what.as_str(), place.as_str()))
        .collect();
    let session = "until this Claude is closed";
    let file = "in .claude/settings.local.json of the workspace";
    assert_eq!(
        grants[..2],
        [
            ("Bash: touch b *", file),
            ("WebFetch, whatever it does", file)
        ]
    );
    assert_eq!(grants[2], ("Work in the folder /tmp", session));
    assert!(grants[3].0.starts_with("Accept edits: Changes files"));
    assert!(grants[4].0.contains("castSpell"), "{grants:?}");

    let decision = test.decided(&id, &request, &Decision::AllowAlways);
    assert_eq!(decision["updatedPermissions"], suggestions);
    // The mode came with it and ends with it.
    assert_eq!(test.options(&id).mode, Mode::AcceptEdits);
    test.home.talks.keep_draft(&id, "kept").unwrap();
    drop(test);
    let test = world.open();
    test.list();
    assert_eq!(test.options(&id).mode, Mode::Ask);
    assert_eq!(test.told(&id, "flag permission-mode"), "default");
}

#[test]
fn a_no_carries_the_reason_and_care_is_asked_for() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    let asked = json!([{
        "tool_name": "Edit", "decision_reason": "It is a secret", "default_to_no": true,
        "input": { "file_path": "src/../../x", "old_string": "a", "new_string": "b" },
    }]);
    let request = test.ask_for(&id, &asked).remove(0);
    let outside = test.cwd.parent().unwrap().join("x");
    let warning = format!("It is outside of the workspace: {}", outside.display());
    let expected = [warning.as_str(), "It is a secret"];
    assert_eq!(permission(&request).warnings, expected);
    assert!(permission(&request).needs_care);
    let decision = test.decided(&id, &request, &Decision::Deny(" Use y ".into()));
    assert_eq!(decision["behavior"], "deny");
    assert_eq!(decision["message"], "Use y");
}

#[test]
fn more_can_ask_at_once_and_each_gets_its_answer() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    let started = json!({
        "type": "system", "subtype": "task_started", "task_id": "agent-1", "description": "Find it",
    });
    test.ask(&id, &format!("raw {started}"));
    let bash = |command: &str, agent: &str| json!({ "tool_name": "Bash", "input": { "command": command }, "agent_id": agent });
    let asked = json!([
        bash("one", "agent-1"),
        { "tool_name": "Bash", "input": { "command": "two" } },
        bash("three", "agent-2"),
    ]);
    let requests = test.ask_for(&id, &asked);
    let askers: Vec<_> = requests.iter().map(|it| it.asker.as_deref()).collect();
    assert_eq!(askers, [Some("Find it"), None, Some("a subagent")]);
    // Not in the order they came.
    test.answer(&id, &requests[1], &Decision::Allow);
    test.answer(&id, &requests[2], &Decision::Deny("three".into()));
    let left = test.chat(&id).requests;
    assert_eq!(left, requests[..1]);
    assert_eq!(test.status(&id), ThreadStatus::Waiting);
    test.decide(&id, &left[0], &Decision::Deny("one".into()));
    let decisions: Value = serde_json::from_str(&test.last_answer(&id)).unwrap();
    assert_eq!(decisions[0]["message"], "one");
    assert_eq!(decisions[1]["behavior"], "allow");
    assert_eq!(decisions[2]["message"], "three");
}

#[test]
fn questions_are_answered_by_choices_and_own_words() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    let question = |text: &str, is_multiple: bool| {
        json!({
            "question": text, "header": "Look", "multiSelect": is_multiple,
            "options": [
                { "label": "Red", "description": "Warm", "preview": "#f00" },
                { "label": "Blue", "description": "Cold" },
            ],
        })
    };
    let input = json!({ "questions": [
        question("Which?", false), question("Which ones?", true), question("Why?", false),
    ] });
    let asked = json!([{ "tool_name": "AskUserQuestion", "input": input }]);
    let request = test.ask_for(&id, &asked).remove(0);
    let RequestKind::Questions(questions) = &request.kind else {
        panic!("{request:?}")
    };
    assert_eq!(questions.len(), 3);
    let choice = |label: &str, description: &str, preview: Option<&str>| Choice {
        label: label.into(),
        description: description.into(),
        preview: preview.map(str::to_string),
    };
    let expected = Question {
        text: "Which ones?".into(),
        header: "Look".into(),
        choices: vec![
            choice("Red", "Warm", Some("#f00")),
            choice("Blue", "Cold", None),
        ],
        is_multiple: true,
    };
    assert_eq!(questions[1], expected);
    // Neither a plain yes nor half of the answers is an answer.
    for wrong in [Decision::Allow, Decision::Answers(vec![Vec::new()])] {
        let wrong = test.home.talks.answer(&id, &request.id, &wrong);
        refusal(wrong);
    }
    let answers = [vec!["Red"], vec!["Blue", "green too"], vec![]];
    let answers = answers.map(|it| it.into_iter().map(String::from).collect());
    let decision = test.decided(&id, &request, &Decision::Answers(answers.into()));
    let mut expected = input;
    expected["answers"] = json!({
        "Which?": "Red", "Which ones?": "Blue, green too", "Why?": "[No preference]",
    });
    assert_eq!(decision["updatedInput"], expected);

    let request = test.ask_for(&id, &asked).remove(0);
    let decision = test.decided(&id, &request, &no());
    let message = decision["message"].as_str().unwrap();
    assert!(message.contains("does not want to answer"), "{message}");
    // One that cannot be read does not hold Claude for ever.
    let broken =
        test.told(&id, r#"ask [{"tool_name":"AskUserQuestion","input":{}}]"#);
    assert!(broken.contains("as a plain text"), "{broken}");
}

#[test]
fn a_form_of_a_server_is_declined_with_a_note() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    assert!(test.told(&id, "form").contains("decline"));
    let note = test.chat(&id).note.unwrap();
    assert!(note.contains("server docs"), "{note}");
    assert!(note.contains("Who are you?"), "{note}");
    test.ask(&id, "echo hi");
    assert_eq!(test.chat(&id).note, None);
}

#[test]
fn the_context_is_known_after_a_turn_and_from_the_disk() {
    let world = World::new();
    let usage = json!({ "input_tokens": 5, "cache_read_input_tokens": 100, "output_tokens": 7 });
    let test = world.open();
    let id = test.create();
    assert_eq!(test.chat(&id).context, None);
    // It grows with each answer, though its parts are told only after the turn.
    let answer = |parent: Option<&str>| {
        json!({
            "type": "assistant", "parent_tool_use_id": parent,
            "message": { "id": "a", "content": [], "usage": usage },
        })
    };
    test.send(&id, &format!("raw {}", answer(None)));
    test.wait(&id, |it| {
        let context = &it.chat.as_ref().unwrap().context;
        context.as_ref().is_some_and(|it| it.max.is_some())
    });
    let expected = ContextUse {
        used: 50,
        max: Some(200),
        parts: vec![("Messages".into(), 50)],
    };
    assert_eq!(test.chat(&id).context, Some(expected));

    // Of a stored conversation only what its last answer has read is known.
    let cwd = world.cwd();
    let stored = ThreadId::new(uuid(1));
    let said = [Said::User("Hi"), Said::Claude("Hello")];
    world
        .stored
        .store(&cwd, stored.as_str(), &said, Duration::ZERO);
    test.list();
    assert_eq!(test.said(&stored).len(), 3);
    let context = test.chat(&stored).context;
    assert!(context.is_none_or(|it| it.max.is_none()));
}

#[test]
fn the_queue_is_sent_one_by_one_and_can_be_changed() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    test.send(&id, r#"use Bash {"command":"ls"}"#);
    let request = test.wait_for_request(&id);
    for text in ["echo one", "echo two", "echo three", "echo four"] {
        test.send_as(&id, text, SendMode::WhenDone);
    }
    let of = |text: &str| test.queued(&id, text);
    test.home.talks.raise_queued(&id, of("echo three")).unwrap();
    test.home.talks.raise_queued(&id, of("echo one")).unwrap();
    let taken = test.home.talks.take_queued(&id, of("echo four")).unwrap();
    assert_eq!(taken, "echo four");
    assert_eq!(test.queue(&id), ["echo one", "echo three", "echo two"]);
    assert_eq!(test.chat(&id).queue.held, None);
    let gone = test.home.talks.take_queued(&id, 1000).map(drop);
    refusal(gone);

    while test.events.try_recv().is_ok() {}
    test.answer(&id, &request, &Decision::Allow);
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    assert_eq!(test.queue(&id), [] as [&str; 0]);
    assert_eq!(test.users(&id)[1..], ["echo one", "echo three", "echo two"]);
    assert_eq!(test.last_answer(&id), "two");
    // It is done only once, after all of them.
    assert_eq!(test.next_state().status, ThreadStatus::Working);
    assert_eq!(test.next_state().status, ThreadStatus::Idle);
}

#[test]
fn messages_sent_while_claude_works_leave_together_before_the_queue() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    test.send(&id, r#"use Bash {"command":"ls"}"#);
    let request = test.wait_for_request(&id);
    test.send_as(&id, "echo last", SendMode::WhenDone);
    for text in ["echo one", "two", "/three", "echo four"] {
        test.send(&id, text);
    }
    let chat = test.chat(&id);
    let holds =
        |at: usize| chat.queue.waits_for(&chat.queue.messages[at], &chat.moment);
    assert_eq!(
        [holds(0), holds(4)],
        [Some(Hold::Turn), Some(Hold::Request)]
    );
    test.answer(&id, &request, &Decision::Allow);
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    let expected = ["echo one\n\ntwo", "/three", "echo four", "echo last"];
    assert_eq!(test.users(&id)[1..], expected);
}

#[test]
fn a_message_sent_now_waits_until_claude_has_its_answer() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    test.send(&id, r#"use Bash {"command":"ls"}"#);
    let request = test.wait_for_request(&id);
    test.send(&id, "echo later");
    for text in ["one", "two"] {
        test.send_as(&id, text, SendMode::Now);
    }
    let chat = test.chat(&id);
    let hold = chat.queue.waits_for(&chat.queue.messages[0], &chat.moment);
    assert_eq!(hold, Some(Hold::Request));
    test.answer(&id, &request, &Decision::Allow);
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    assert_eq!(test.users(&id)[1..], ["one", "two", "echo later"]);
    assert_eq!(test.last_answer(&id), "later");
}

#[test]
fn a_message_sent_now_does_not_end_the_turn() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    test.send(&id, "write one");
    test.wait(&id, |it| it.items.len() == 2);
    test.send_as(&id, "echo two", SendMode::WhenDone);
    test.send(&id, "echo three");
    let two = test.queued(&id, "echo two");
    test.home.talks.send_queued(&id, two).unwrap();
    test.wait(&id, |it| {
        it.chat.as_ref().unwrap().queue.messages[0].is_given()
    });
    let chat = test.chat(&id);
    let given = &chat.queue.messages[0];
    assert_eq!((given.id, given.mode), (two, SendMode::Now));
    let hold = chat.queue.waits_for(given, &chat.moment);
    assert_eq!(hold, Some(Hold::Step));
    assert_eq!(test.said(&id), ["user: write one", "claude: one"]);
    assert_eq!(test.status(&id), ThreadStatus::Working);

    // It can be taken back until it is read.
    let taken = test.home.talks.take_queued(&id, two).unwrap();
    assert_eq!(taken, "echo two");
    assert_eq!(test.queue(&id), ["echo three"]);

    // A stop gives it back, and it waits like the others.
    test.send_as(&id, "echo four", SendMode::Now);
    test.home.talks.stop(&id).unwrap();
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    let queue = test.chat(&id).queue;
    assert_eq!(queue.held, Some("Claude was stopped"));
    assert!(!queue.messages.iter().any(Queued::is_given));
    assert_eq!(test.queue(&id), ["echo four", "echo three"]);
    assert_eq!(test.said(&id).len(), 4);

    test.home.talks.clear_queue(&id).unwrap();
    assert_eq!(test.queue(&id), [] as [&str; 0]);
    assert_eq!(test.chat(&id).queue.held, None);
}

#[test]
fn what_claude_has_not_read_in_the_turn_begins_the_next_one() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    // It asks and uses no tool, so the turn ends before the message can go into it.
    test.send(
        &id,
        r#"ask [{"tool_name":"A","input":{}},{"tool_name":"B","input":{}}]"#,
    );
    let first = test.wait_for_request(&id);
    test.send_as(&id, "echo now", SendMode::Now);
    test.answer(&id, &first, &Decision::Allow);
    let second = test.wait_for_request(&id);
    test.answer(&id, &second, &Decision::Allow);
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    let said = test.said(&id);
    let expected = ["Done", "user: echo now", "claude: now", "Done"];
    assert_eq!(said[said.len() - 4..], expected, "{said:#?}");
    assert_eq!(test.queue(&id), [] as [&str; 0]);
}

/// Claude Code says these when what runs in the background changes.
fn tasks(running: &[Value]) -> Value {
    json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": running })
}

fn state(state: &str) -> Value {
    json!({ "type": "system", "subtype": "session_state_changed", "state": state })
}

#[test]
fn the_queue_waits_for_the_background_and_for_what_claude_says_of_it() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    let task = json!({ "task_id": "t", "task_type": "shell" });
    // One that Claude Code has for itself is always there.
    let own = json!({ "task_id": "o", "ambient": true });
    test.ask(&id, &format!("raw {}", tasks(&[task, own.clone()])));
    let go = world.folder.path().join("go");
    let said = json!({
        "type": "assistant", "parent_tool_use_id": null,
        "message": { "id": "self", "content": [{ "type": "text", "text": "It has ended" }] },
    });
    let end = json!({ "type": "result", "subtype": "success" });
    let init = json!({ "type": "system", "subtype": "init" });
    let messages = json!([
        tasks(&[own]),
        state("running"),
        init,
        said,
        end,
        state("idle")
    ]);
    test.ask(&id, &format!("when {} {messages}", go.display()));

    test.send_as(&id, "echo last", SendMode::WhenDone);
    let chat = test.chat(&id);
    let hold = chat.queue.waits_for(&chat.queue.messages[0], &chat.moment);
    assert_eq!(hold, Some(Hold::Background(1)));
    // What is only sent need not wait for it.
    test.ask(&id, "echo sent");
    assert_eq!(test.queue(&id), ["echo last"]);

    fs::write(go, "").unwrap();
    test.wait(&id, |it| {
        it.chat.as_ref().unwrap().queue.messages.is_empty()
    });
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    let said = test.said(&id);
    let expected = [
        "claude: It has ended",
        "Done",
        "user: echo last",
        "claude: last",
        "Done",
    ];
    assert_eq!(said[said.len() - 5..], expected, "{said:#?}");
}

#[test]
fn the_queue_goes_on_by_itself_when_claude_says_nothing() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    let task = json!({ "task_id": "t", "task_type": "shell" });
    test.ask(&id, &format!("raw {}", tasks(&[task])));
    let go = world.folder.path().join("go");
    let messages = json!([tasks(&[])]);
    test.ask(&id, &format!("when {} {messages}", go.display()));
    test.send_as(&id, "echo last", SendMode::WhenDone);
    while test.events.try_recv().is_ok() {}
    fs::write(go, "").unwrap();
    test.wait(&id, |it| it.thread.status == ThreadStatus::Working);
    let chat = test.chat(&id);
    if let [message] = &chat.queue.messages[..] {
        let hold = chat.queue.waits_for(message, &chat.moment);
        assert_eq!(hold, Some(Hold::Settling));
    }
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    assert_eq!(test.last_answer(&id), "last");
    // Nobody is told that it is done while it only waits.
    assert_eq!(test.next_state().status, ThreadStatus::Working);
    assert_eq!(test.next_state().status, ThreadStatus::Idle);
}

#[test]
fn a_question_of_claude_holds_the_queue() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    test.send(&id, r#"use Bash {"command":"ls"}"#);
    let request = test.wait_for_request(&id);
    test.send(&id, "echo **Shall I go on?**");
    test.send_as(&id, "echo last", SendMode::WhenDone);
    test.answer(&id, &request, &Decision::Allow);
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    let chat = test.chat(&id);
    let hold = chat.queue.waits_for(&chat.queue.messages[0], &chat.moment);
    assert_eq!(hold, Some(Hold::Question));
    test.send(&id, "echo yes");
    test.wait(&id, |it| {
        it.chat.as_ref().unwrap().queue.messages.is_empty()
    });
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    assert_eq!(test.last_answer(&id), "last");
}

/// Claude Code need not say that it has done all. The time alone ends the wait then, and nothing leaves.
#[test]
fn a_thread_that_waits_for_the_user_after_the_background_does_not_work() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    let task = json!({ "task_id": "t", "task_type": "shell" });
    test.ask(&id, &format!("raw {}", tasks(&[task])));
    let go = world.folder.path().join("go");
    let messages = json!([tasks(&[])]);
    test.ask(&id, &format!("when {} {messages}", go.display()));
    test.ask(&id, "echo Shall I go on?");
    test.send_as(&id, "echo last", SendMode::WhenDone);
    while test.events.try_recv().is_ok() {}
    fs::write(go, "").unwrap();
    test.wait(&id, |it| it.thread.status == ThreadStatus::Working);
    assert_eq!(test.next_state().status, ThreadStatus::Working);
    test.wait(&id, |it| {
        let chat = it.chat.as_ref().unwrap();
        let hold = chat.queue.waits_for(&chat.queue.messages[0], &chat.moment);
        hold == Some(Hold::Question)
    });
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    // The lists are told of it too.
    assert_eq!(test.next_state().status, ThreadStatus::Idle);
}

#[test]
fn after_a_stop_an_error_and_a_restart_the_queue_waits() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    let held = |test: &Test| test.chat(&id).queue.held.unwrap();
    test.send(&id, "write one");
    test.wait(&id, |it| it.items.len() == 2);
    test.send(&id, "echo two");
    test.home.talks.stop(&id).unwrap();
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    assert_eq!(held(&test), "Claude was stopped");
    // A message of the user goes on with it.
    test.ask(&id, "echo three");
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    assert_eq!(test.users(&id)[1..], ["echo three", "echo two"]);

    test.send(&id, r#"use Bash {"command":"ls"}"#);
    let request = test.wait_for_request(&id);
    let failure = json!({
        "type": "result", "subtype": "error_during_execution", "is_error": true, "errors": ["Broken"],
    });
    test.send(&id, &format!("raw {failure}"));
    test.send_as(&id, "echo four", SendMode::WhenDone);
    test.answer(&id, &request, &Decision::Allow);
    test.wait(&id, |it| it.chat.as_ref().unwrap().queue.held.is_some());
    assert_eq!(held(&test), "The last answer has failed");
    assert_eq!(test.queue(&id), ["echo four"]);

    test.send(&id, "write five");
    test.wait(&id, |it| it.thread.status == ThreadStatus::Working);
    test.send(&id, "crash");
    drop(test);
    let test = world.open();
    test.list();
    assert_eq!(held(&test), "Aigent was closed meanwhile");
    assert_eq!(test.queue(&id), ["crash", "echo four"]);
    // The Claude that falls leaves the rest waiting too.
    let starts = world.claude.starts().len();
    let crash = test.queued(&id, "crash");
    test.home.talks.send_queued(&id, crash).unwrap();
    test.wait(&id, |it| it.thread.status == ThreadStatus::Failed);
    assert_eq!(held(&test), "Claude has ended");
    let four = test.queued(&id, "echo four");
    test.home.talks.send_queued(&id, four).unwrap();
    test.wait(&id, |it| it.thread.status == ThreadStatus::Idle);
    assert_eq!(test.last_answer(&id), "four");
    assert_eq!(world.claude.starts().len(), starts + 2);
}

#[test]
fn a_command_that_begins_anew_is_not_sent() {
    let world = World::new();
    let test = world.open();
    let id = test.create();
    assert!(begins_anew("/clear"));
    let error = refusal(test.home.talks.send(&id, "/clear", SendMode::AfterTurn));
    assert!(error.to_string().contains("new thread"), "{error}");
    assert_eq!(test.said(&id), [] as [&str; 0]);
}
