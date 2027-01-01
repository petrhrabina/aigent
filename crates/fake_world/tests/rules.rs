#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

#[path = "../../window/tests/support/project_rules.rs"]
mod project_rules;

use std::time::Duration;

use diagnostics::Failure as _;
use explorer::Files;
use fake_world::FakeWorld;
use page::{Block, Scope};
use project::ProjectId;
use project_rules::World;
use record::Owner;
use thread::{
    Chat, ChatOption, Conversations, Decision, Mode, Place, ProfileId, RequestKind,
    SendMode, ThreadDetail, ThreadId, ThreadStatus, place,
};
use transcript::{ItemContent, Outcome, ToolState};
use workflow::{Engine, NewRun, News, State, WorkflowId};
use workspace::Workspace;
use workspace::WorkspaceId;
use worktree::{Loss, Store as _, Worktree};

const AIGENT: &str = "aigent";

fn world() -> FakeWorld {
    FakeWorld::new(Duration::ZERO)
}

fn aigent() -> WorkspaceId {
    WorkspaceId::new(AIGENT)
}

/// The one of the world with this id.
fn workspace(id: &str) -> Workspace {
    let mut all = workspace::Store::list(&world()).unwrap().into_iter();
    all.find(|it| it.id.as_str() == id).unwrap()
}

fn talks(world: &FakeWorld) -> &dyn Conversations {
    world
}

/// What is for all projects of the workspace.
fn of(workspace: &WorkspaceId) -> Owner {
    Owner {
        workspace: workspace.clone(),
        project: None,
    }
}

fn rules_of<'a>(world: &'a FakeWorld, workspace: &'a Workspace) -> World<'a> {
    World {
        talks: world,
        projects: world,
        worktrees: world,
        workspace,
    }
}

fn project(world: &FakeWorld, of: &str, name: &str) -> ProjectId {
    let projects = project::Store::list(world, &workspace(of).cwd).unwrap();
    let project = projects.into_iter().find(|it| it.name == name);
    project.unwrap().id
}

fn worktrees_of_aigent(world: &FakeWorld) -> Vec<Worktree> {
    worktree::Store::list(world, &workspace(AIGENT).cwd).unwrap()
}

#[test]
fn threads_are_in_all_places_and_survive_their_worktree() {
    let world = world();
    let main = ProfileId::new("main");
    let threads = talks(&world).threads(&aigent(), &main).unwrap().items;
    let worktrees = worktrees_of_aigent(&world);
    let places: Vec<_> = threads.iter().map(|it| place(it, &worktrees)).collect();
    assert!(places.iter().any(|it| matches!(it, Place::Workspace)));
    assert!(places.iter().any(|it| matches!(it, Place::Project(_))));
    assert!(places.iter().any(|it| matches!(it, Place::Worktree(..))));

    let worktree = worktrees[0].clone();
    let inside: Vec<_> = threads
        .iter()
        .filter(|it| it.cwd == worktree.cwd)
        .map(|it| it.id.clone())
        .collect();
    assert_ne!(inside, [] as [thread::ThreadId; 0]);
    let main_folder = workspace(AIGENT).cwd;
    let loss = world.loss(&main_folder, &worktree.id).unwrap();
    let removed =
        worktree::Store::remove(&world, &main_folder, &worktree.id, &loss, false);
    removed.unwrap();
    let worktrees = worktrees_of_aigent(&world);
    for thread in talks(&world).threads(&aigent(), &main).unwrap().items {
        if inside.contains(&thread.id) {
            assert_eq!(
                place(&thread, &worktrees),
                Place::Project(worktree.project.clone().unwrap())
            );
        }
    }
}

fn new_thread(world: &FakeWorld) -> ThreadId {
    talks(world)
        .add(&aigent(), &ProfileId::new("main"), None)
        .unwrap()
        .id
}

/// The id of what Claude asks about, the tool and all that it would do.
fn request_of(world: &FakeWorld, id: &ThreadId) -> (String, String, String) {
    let request = chat(world, id).1.requests.remove(0);
    let RequestKind::Permission(asked) = request.kind else {
        panic!("{request:?}")
    };
    (request.id, asked.tool, asked.input)
}

fn queue(chat: &Chat) -> Vec<&str> {
    chat.queue
        .messages
        .iter()
        .map(|it| it.text.as_str())
        .collect()
}

fn chat(world: &FakeWorld, id: &ThreadId) -> (ThreadDetail, Chat) {
    let detail = talks(world).read(id).unwrap();
    let chat = detail.chat.clone().unwrap();
    (detail, chat)
}

#[test]
fn projects_are_named_described_and_archived() {
    let (world, workspace) = (world(), workspace(AIGENT));
    let rules = rules_of(&world, &workspace);
    project_rules::projects_are_named_described_and_archived(rules);
}

#[test]
fn a_worktree_has_one_main_thread_which_survives_it() {
    let (world, workspace) = (world(), workspace(AIGENT));
    let rules = rules_of(&world, &workspace);
    project_rules::a_worktree_has_one_main_thread_which_survives_it(rules);
}

#[test]
fn a_new_thread_moves_only_inside_its_workspace() {
    let (world, own, other) = (world(), workspace(AIGENT), workspace("builders"));
    let rules = rules_of(&world, &own);
    project_rules::a_new_thread_moves_only_inside_its_workspace(rules, &other);
}

#[test]
fn nothing_goes_with_a_worktree_that_was_not_agreed_to() {
    let world = world();
    let worktree = worktrees_of_aigent(&world).remove(0);
    let main = workspace(AIGENT).cwd;
    let loss = world.loss(&main, &worktree.id).unwrap();
    assert_ne!(loss.files, [] as [worktree::LostFile; 0]);
    let none = Loss::default();
    for agreed in [&none, &loss] {
        if agreed == &loss {
            world.lock_worktree(&worktree.cwd, "an agent");
        }
        let error =
            worktree::Store::remove(&world, &main, &worktree.id, agreed, false);
        assert!(error.unwrap_err().is_refusal());
    }
}

#[test]
fn each_worktree_of_the_world_has_one_main_thread() {
    let world = world();
    let main = ProfileId::new("main");
    let worktrees = worktrees_of_aigent(&world);
    let threads = talks(&world).threads(&aigent(), &main).unwrap().items;
    for worktree in &worktrees {
        let count = threads.iter().filter(|it| it.cwd == worktree.cwd).count();
        assert_eq!(count, usize::from(!worktree.missing), "{}", worktree.name);
    }
    let missing = worktrees.iter().find(|it| it.missing).unwrap();
    let error = talks(&world)
        .of_worktree(&aigent(), &missing.id, &main, None)
        .unwrap_err();
    assert!(error.is_refusal(), "{error}");
}

#[test]
fn answer_grows_and_the_queue_follows_it() {
    let world = world();
    let id = new_thread(&world);
    assert!(talks(&world).send(&id, "  ", SendMode::AfterTurn).is_err());
    talks(&world)
        .send(&id, "Fix the total\nplease", SendMode::AfterTurn)
        .unwrap();
    talks(&world)
        .send(&id, "And the invoices", SendMode::WhenDone)
        .unwrap();
    talks(&world)
        .send(&id, "Not this one", SendMode::WhenDone)
        .unwrap();
    let queued = chat(&world, &id).1.queue.messages;
    talks(&world).raise_queued(&id, queued[1].id).unwrap();
    assert_eq!(
        queue(&chat(&world, &id).1),
        ["Not this one", "And the invoices"]
    );
    assert_eq!(
        talks(&world).take_queued(&id, queued[1].id).unwrap(),
        "Not this one"
    );
    assert!(talks(&world).take_queued(&id, queued[1].id).is_err());

    let (detail, state) = chat(&world, &id);
    assert_eq!(detail.thread.title, "Fix the total");
    assert_eq!(detail.thread.status, ThreadStatus::Working);
    assert_eq!(queue(&state), ["And the invoices"]);

    world.skip(Duration::from_secs(60));
    let (detail, state) = chat(&world, &id);
    assert_eq!(detail.thread.status, ThreadStatus::Idle);
    assert_eq!(queue(&state), [] as [&str; 0]);
    let asked: Vec<_> = detail
        .items
        .iter()
        .filter(|it| matches!(it.content, ItemContent::User(_)))
        .collect();
    assert_eq!(asked.len(), 2);
    assert!(detail.items.is_sorted_by_key(|it| it.time));
    let [.., answer, end] = detail.items.as_slice() else {
        panic!("{detail:?}");
    };
    assert!(matches!(answer.content, ItemContent::Assistant(_)));
    assert!(matches!(end.content, ItemContent::TurnEnd(_)));
}

#[test]
fn the_three_ways_to_send_differ() {
    let world = world();
    let id = new_thread(&world);
    let send = |text: &str, mode| talks(&world).send(&id, text, mode).unwrap();
    send("Fix the total", SendMode::AfterTurn);
    send("Last", SendMode::WhenDone);
    send("One", SendMode::AfterTurn);
    send("Two", SendMode::AfterTurn);
    send("In the middle", SendMode::Now);
    let state = chat(&world, &id).1;
    assert_eq!(queue(&state), ["In the middle", "One", "Two", "Last"]);
    assert!(state.queue.messages[0].is_given());

    world.skip(Duration::from_secs(120));
    let (detail, state) = chat(&world, &id);
    assert_eq!(queue(&state), [] as [&str; 0]);
    let mut turns = vec![Vec::new()];
    for item in &detail.items {
        match &item.content {
            ItemContent::User(text) => {
                turns.last_mut().unwrap().push(text.as_str());
            }
            ItemContent::TurnEnd(_) => turns.push(Vec::new()),
            _ => {}
        }
    }
    let expected: [&[&str]; 4] = [
        &["Fix the total", "In the middle"],
        &["One\n\nTwo"],
        &["Last"],
        &[],
    ];
    assert_eq!(turns, expected);
}

#[test]
fn the_mode_that_asks_waits_for_each_answer() {
    let world = world();
    let ask = || {
        let id = new_thread(&world);
        talks(&world)
            .choose(&id, &ChatOption::Mode(Mode::Ask))
            .unwrap();
        talks(&world)
            .send(&id, "Fix it", SendMode::AfterTurn)
            .unwrap();
        world.skip(Duration::from_secs(60));
        let (detail, chat) = chat(&world, &id);
        assert_eq!(detail.thread.status, ThreadStatus::Waiting);
        assert_eq!(chat.requests.len(), 1);
        assert_eq!(request_of(&world, &id).1, "Edit");
        id
    };

    // The permission holds for one step only, the command asks again.
    let allowed = ask();
    let (asked, ..) = request_of(&world, &allowed);
    talks(&world)
        .answer(&allowed, &asked, &Decision::Allow)
        .unwrap();
    world.skip(Duration::from_secs(60));
    assert!(request_of(&world, &allowed).2.contains("cargo test"));

    let rejected = ask();
    let (asked, ..) = request_of(&world, &rejected);
    let no = Decision::Deny(String::new());
    talks(&world).answer(&rejected, &asked, &no).unwrap();
    world.skip(Duration::from_secs(60));
    let (detail, _) = chat(&world, &rejected);
    assert_eq!(detail.thread.status, ThreadStatus::Idle);
    assert!(detail.items.iter().any(
        |it| matches!(&it.content, ItemContent::Tool(tool) if tool.state == ToolState::Failed)
    ));
    assert!(talks(&world).answer(&rejected, &asked, &no).is_err());

    // Switching to Auto answers for the user.
    let switched = ask();
    talks(&world)
        .choose(&switched, &ChatOption::Mode(Mode::Auto))
        .unwrap();
    world.skip(Duration::from_secs(60));
    let (detail, _) = chat(&world, &switched);
    assert_eq!(detail.thread.status, ThreadStatus::Idle);
}

#[test]
fn stopped_and_failed_answers_keep_the_queue() {
    let world = world();
    let id = new_thread(&world);
    talks(&world)
        .send(&id, "Fix it", SendMode::AfterTurn)
        .unwrap();
    talks(&world)
        .send(&id, "Next", SendMode::AfterTurn)
        .unwrap();
    talks(&world).stop(&id).unwrap();
    assert!(talks(&world).stop(&id).is_err());
    world.skip(Duration::from_secs(60));
    let (detail, state) = chat(&world, &id);
    assert_eq!(detail.thread.status, ThreadStatus::Idle);
    assert_eq!(queue(&state), ["Next"]);
    assert!(state.queue.held.is_some());
    let [.., stopped, end] = detail.items.as_slice() else {
        panic!("{detail:?}");
    };
    assert_eq!(stopped.content, ItemContent::Stopped);
    assert!(matches!(
        &end.content,
        ItemContent::TurnEnd(end) if end.outcome == Outcome::Stopped
    ));

    talks(&world)
        .send(&id, "Now fail", SendMode::AfterTurn)
        .unwrap();
    world.skip(Duration::from_secs(60));
    let (detail, state) = chat(&world, &id);
    assert_eq!(detail.thread.status, ThreadStatus::Failed);
    assert_eq!(queue(&state), ["Next"]);
    assert!(state.queue.held.is_some());
}

#[test]
fn agent_gets_pages_of_the_workspace_and_then_of_its_project() {
    let world = world();
    let acp = project(&world, AIGENT, "Remove ACP");
    let context = page::Source::context(&world, &aigent(), &acp)
        .unwrap()
        .items;
    let of_project: Vec<_> = context
        .iter()
        .map(|it| matches!(it.scope, Scope::Project(_)))
        .collect();
    assert!(of_project.is_sorted());
    assert_eq!(of_project.iter().filter(|it| **it).count(), 2);
    // Folders are walked through, but they are not in the context themselves.
    assert!(context.iter().any(|it| it.page.id == "panels/projects.mdx"));
    assert!(context.iter().all(|it| !it.page.is_folder));
}

/// The files of real projects were not written as templates.
#[test]
fn every_page_can_be_read_but_the_one_that_is_broken() {
    let world = world();
    let mut broken = Vec::new();
    for workspace in workspace::Store::list(&world).unwrap() {
        let projects = project::Store::list(&world, &workspace.cwd).unwrap();
        let projects = projects.into_iter().map(|it| Scope::Project(it.id));
        for scope in projects.chain([Scope::Workspace(workspace.id)]) {
            for page in page::Source::search(&world, &scope, "").unwrap() {
                let Ok(content) = page::Source::follow(&world, &scope, &page.id)
                else {
                    broken.push(page.id);
                    continue;
                };
                assert_eq!(content.title, page.title);
                assert!(!content.blocks.is_empty(), "{}", page.id);
                let mut blocks = content.blocks.iter();
                let is_text = |it: &Block| matches!(it, Block::Text(_));
                assert!(blocks.all(is_text), "{}: {:?}", page.id, content.blocks);
            }
        }
    }
    assert_eq!(broken, ["release/rollback.mdx"]);
}

#[test]
fn a_workflow_runs_once_at_a_time_and_its_end_is_told_once() {
    let world = world();
    let engine: &dyn Engine = &world;
    let research = project(&world, AIGENT, "Rewrite to GPUI");
    let new = |workflow: &str| NewRun {
        workflow: WorkflowId::new(workflow),
        project: research.clone(),
        worktree: None,
        input: None,
        max_cost_usd: 100.0,
    };
    let refused = |new: &NewRun| engine.start(new).unwrap_err().is_refusal();
    assert!(refused(&NewRun {
        max_cost_usd: 1.0,
        ..new("context")
    }));
    let mut news = engine.changed();
    let run = engine.start(&new("context")).unwrap();
    assert!(refused(&new("context")));
    assert_eq!(engine.busy()[0].run, run);
    let mut ends = || {
        let told = std::iter::from_fn(|| news.try_recv().ok());
        let ends = told.filter(|it| matches!(it, News::Ended { .. }));
        ends.count()
    };
    assert_eq!(ends(), 0);
    assert!(engine.archive(&run).is_err());

    world.skip(Duration::from_mins(15));
    let runs = engine.runs(&aigent()).unwrap().items;
    assert_eq!((&runs[0].id, runs[0].state), (&run, State::Done));
    let alone = engine.run(&run).unwrap();
    assert_eq!(
        (alone.id, alone.steps),
        (runs[0].id.clone(), runs[0].steps.clone())
    );
    assert_eq!((ends(), engine.busy().len()), (1, 0));
    world.skip(Duration::from_secs(1));
    assert_eq!(ends(), 0);
    assert!(engine.stop(&run).is_err());
    engine.archive(&run).unwrap();
    engine.start(&new("context")).unwrap();

    // An archived run stays in the history.
    assert!(
        engine
            .runs(&aigent())
            .unwrap()
            .items
            .iter()
            .any(|it| it.id == run && it.archived)
    );
    // A workflow of another workspace cannot be run.
    assert!(engine.start(&new("release")).is_err());
}

#[test]
fn what_is_written_down_is_what_runs() {
    let world = world();
    let engine: &dyn Engine = &world;
    let research = project(&world, AIGENT, "Rewrite to GPUI");
    // Those of the world can be written down too.
    let workspaces = workspace::Store::list(&world).unwrap();
    for workspace in &workspaces {
        for workflow in engine.workflows(&workspace.id).unwrap().items {
            let known = engine.definition(&workflow.id).unwrap();
            let problems = engine.check(&of(&workspace.id), &known);
            assert_eq!(problems.unwrap(), [], "{}", workflow.name);
        }
    }
    let step = |id: &str, from: &[&str], url: &str| {
        serde_json::json!({ "id": id, "brick": "fetch", "from": from, "output": "note",
            "settings": { "url": url } })
    };
    let definition = |url: &str| {
        serde_json::json!({ "name": "Two", "input": "issue_ref", "steps": [
            step("one", &[], "https://a.example"), step("two", &["one"], url) ] })
    };
    let save = |id: Option<&WorkflowId>, url: &str| {
        engine.save(&of(&aigent()), id, &definition(url))
    };
    assert!(save(None, "file:///a").unwrap_err().is_refusal());
    let id = save(None, "https://b.example").unwrap();
    let mut new = NewRun {
        workflow: id.clone(),
        project: research,
        worktree: None,
        input: None,
        max_cost_usd: 0.0,
    };
    assert!(engine.start(&new).is_err());
    new.input = Some(serde_json::json!({ "number": 5 }));
    let run = engine.start(&new).unwrap();
    world.skip(Duration::from_secs(60));
    let ended = engine.run(&run).unwrap();
    assert_eq!((ended.state, &ended.input), (State::Done, &new.input));
    let sample = serde_json::json!({ "text": "A sample" });
    assert_eq!(ended.steps[1].output, Some(sample));

    save(Some(&id), "https://b.example/fail").unwrap();
    let run = engine.start(&new).unwrap();
    world.skip(Duration::from_secs(60));
    let failed = engine.run(&run).unwrap();
    assert_eq!(failed.failure().unwrap().0.name, "two");
    engine.remove(&id).unwrap();
    assert!(engine.definition(&id).is_err());
    assert_eq!(engine.run(&run).unwrap().workflow.name, "Two");
}

#[test]
fn broken_things_say_why() {
    let world = world();
    let empty = WorkspaceId::new("phpilot");
    let main = ProfileId::new("main");
    // When the window reads them by itself, and when the user comes.
    for _ in 0..2 {
        let error = talks(&world).threads(&empty, &main).unwrap_err();
        assert_eq!(loadable::causes(&error).len(), 2);
    }
    assert!(talks(&world).threads(&empty, &main).is_ok());
    assert_eq!(
        Engine::workflows(&world, &empty).unwrap().items,
        [] as [std::sync::Arc<workflow::Workflow>; 0]
    );

    let builders = talks(&world)
        .threads(&WorkspaceId::new("builders"), &main)
        .unwrap();
    assert_eq!(builders.problems.len(), 1);
    assert_ne!(builders.items, [] as [thread::Thread; 0]);

    let scope = Scope::Workspace(aigent());
    assert!(page::Source::follow(&world, &scope, "release/rollback.mdx").is_err());

    let threads = talks(&world).threads(&aigent(), &main).unwrap().items;
    let locked = threads
        .iter()
        .find(|it| it.title.contains("locked"))
        .unwrap();
    assert!(talks(&world).put_away(&locked.id, true).is_err());

    let worktrees = worktrees_of_aigent(&world);
    let missing = worktrees.iter().find(|it| it.missing).unwrap();
    assert!(world.entries(&missing.cwd, "", &[]).is_err());

    let builders = WorkspaceId::new("builders");
    let failed = Engine::runs(&world, &builders).unwrap().items.remove(0);
    assert_eq!(failed.failure().unwrap().0.name, "Publish");
}

/// The world goes on by the real time too, not only when a test moves it. Who reads first must not be the
/// only one who learns of it, or a list would say for ever that Claude works.
#[test]
fn an_end_that_a_reading_has_found_is_told() {
    let world = world();
    let mut news = talks(&world).changed();
    let (read, listed) = (new_thread(&world), new_thread(&world));
    // The one that is read is the last to end, so the other one is at its end by then too.
    for id in [&listed, &read] {
        talks(&world).send(id, "fail", SendMode::AfterTurn).unwrap();
    }
    while chat(&world, &read).0.thread.status == ThreadStatus::Working {
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut ended = Vec::new();
    while let Ok(news) = news.try_recv() {
        if let thread::News::Listed { thread, was, .. } = news
            && thread.status == ThreadStatus::Failed
        {
            assert_eq!(was, ThreadStatus::Working);
            ended.push(thread.id);
        }
    }
    // Also of the one that nobody has read. Each is told once, whichever comes first.
    assert_eq!(ended.len(), 2, "{ended:?}");
    assert!(
        ended.contains(&read) && ended.contains(&listed),
        "{ended:?}"
    );
}
