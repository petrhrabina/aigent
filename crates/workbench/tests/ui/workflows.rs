//! Workflows in the window: one is put together from bricks, started and watched. What holds for both
//! worlds runs over both. Over the real one the server is in the test and Claude is played by
//! `StandInClaude`, so nothing is paid for.

use std::cell::RefCell;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::thread;

use diagnostics::capture_all_threads;
use gpui_kit::{ElementId, SharedString, size};
use serde_json::{Value, json};
use window::LocalParts;
use window::Notice;
use workflow::{Engine as _, RunId, State, StepKey, Workflows};
use workspace::Store as _;

use super::pages::{folders, table_of};
use super::real::{open_again, open_store};
use super::*;

/// What the server says to everybody, the same as the one of the mock.
const ANSWER: &str = r#"{ "author": { "name": "Jana" },
    "description": "The discount is taken twice.", "labels": ["bug", "orders"],
    "title": "The total is wrong" }"#;

/// The places of two parts of it in the list.
const DESCRIPTION: usize = 2;
const TITLE: usize = 5;

/// Answers each request, as long as the test runs.
fn server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        for connection in listener.incoming() {
            let mut connection = connection.unwrap();
            let mut request = Vec::new();
            let mut piece = [0; 1024];
            while !request.windows(4).any(|it| it == b"\r\n\r\n") {
                match connection.read(&mut piece) {
                    Ok(count) if count > 0 => {
                        request.extend_from_slice(&piece[..count]);
                    }
                    _ => break,
                }
            }
            let length = ANSWER.len();
            let answer = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                 Content-Length: {length}\r\nConnection: close\r\n\r\n{ANSWER}"
            );
            // Who has asked can be gone.
            drop(connection.write_all(answer.as_bytes()));
        }
    });
    format!("http://{address}/issues/{{{{number}}}}")
}

fn id(text: &str) -> ElementId {
    SharedString::from(text.to_string()).into()
}

impl<B: 'static> Test<B> {
    /// So high that all fields of a step can be clicked.
    fn enlarge(&self, cx: &mut TestAppContext) {
        VisualTestContext::from_window(self.window, cx)
            .simulate_resize(size(px(1600.), px(4000.)));
        self.draw(cx);
    }

    /// Writes over what is in the field.
    fn fill(&self, field: &str, text: &str, cx: &mut TestAppContext) {
        self.click(id(field), cx);
        self.press("cmd-a", cx);
        self.press("backspace", cx);
        self.write(text, cx);
    }

    /// Opens the menu of a button and clicks on the item. Other places can have the same label, the menu
    /// is above them.
    fn choose_item(
        &self,
        button: impl Into<ElementId>,
        item: &str,
        cx: &mut TestAppContext,
    ) {
        self.click(button, cx);
        let mut cx = VisualTestContext::from_window(self.window, cx);
        let found = cx.update(|window, _| {
            let found = window.find_all_by_label(item);
            let found = found.last().unwrap_or_else(|| panic!("no item {item}"));
            found.bounds()
        });
        cx.simulate_click(found.center(), Modifiers::default());
        self.draw(&mut cx);
    }

    /// Lets the pause before the check pass.
    fn checked(&self, cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_millis(500));
        self.draw(cx);
    }

    fn look_at_workflows<T>(
        &self,
        cx: &TestAppContext,
        read: impl FnOnce(&Workflows) -> T,
    ) -> T {
        self.read_with(cx, |state, cx| read(state.workflows().unwrap().read(cx)))
    }

    fn definition(&self, cx: &TestAppContext) -> Value {
        self.read_with(cx, |state, cx| {
            let (_, draft) = state.active_draft(cx).unwrap();
            draft.definition.ready().unwrap().clone()
        })
    }

    fn is_unsaved(&self, cx: &TestAppContext) -> bool {
        self.read_with(cx, |state, cx| {
            state.active_draft(cx).unwrap().1.is_unsaved()
        })
    }

    /// Makes the workflow that fetches an issue and lets Claude look at it, all by the fields and the
    /// buttons of the editor, and saves it.
    fn put_together(&self, url: &str, cx: &mut TestAppContext) {
        self.enlarge(cx);
        self.act(cx, |state, cx| state.open_panel(Panel::Workflows, cx));
        self.click_label("New workflow", cx);
        self.checked(cx);
        assert_eq!(self.count("problem-name", cx), 1);
        assert_eq!(self.count("problem-steps", cx), 1);
        self.fill("workflow-name", "Research", cx);
        self.choose_item("workflow-input", "issue_ref", cx);

        self.choose_item(
            "add-step",
            "fetch: Asks a server and takes parts of its answer",
            cx,
        );
        self.checked(cx);
        assert_eq!(self.count("open-step", cx), 1);
        // Each problem is at its field.
        assert_eq!(self.count("problem-output", cx), 1);
        assert_eq!(self.count(id("settings/url!"), cx), 1);
        assert_eq!(self.count(id("settings/seconds!"), cx), 0);
        assert_eq!(self.count("problem-name", cx), 0);
        self.choose_item("step-input", "issue_ref", cx);
        self.choose_item("step-output", "issue", cx);
        self.fill("settings/url", url, cx);
        self.checked(cx);
        self.click("from-run", cx);

        // It is tried, and the output is made of two parts of the answer.
        self.fill("input/number", "5", cx);
        self.click("try-step", cx);
        assert_eq!(self.count("trial", cx), 1);
        self.choose_item(("take-part", TITLE), "title", cx);
        self.choose_item(("take-part", DESCRIPTION), "text", cx);
        self.checked(cx);
        assert_eq!(self.count(("step-problems", 0usize), cx), 0);

        self.choose_item(
            "add-step",
            "agent: Asks Claude, the answer has the shape of the output",
            cx,
        );
        assert_eq!(self.count("only-a-run", cx), 1);
        self.choose_item("step-input", "issue", cx);
        self.choose_item("step-output", "findings", cx);
        self.checked(cx);
        // Only what fits is offered, the other says why not.
        assert_eq!(self.count("why-not-run", cx), 1);
        assert_eq!(self.count("why-not-fetch", cx), 0);
        self.click("from-run", cx);
        self.click("from-fetch", cx);
        let instructions = r#"json {"title":"Crash","findings":["The cause"]}"#;
        self.fill("settings/instructions", instructions, cx);
        self.fill("settings/model", "haiku", cx);
        self.click("step-record", cx);
        self.choose_item("record-key", "title", cx);
        self.checked(cx);
        let problems = self.read_with(cx, |state, cx| {
            state.active_draft(cx).unwrap().1.problems.clone().unwrap()
        });
        assert_eq!(problems, []);

        let expected = json!({ "name": "Research", "input": "issue_ref", "steps": [
            { "id": "fetch", "brick": "fetch", "from": ["run"], "input": "issue_ref",
                "output": "issue", "settings": { "url": url, "pick": {
                    "title": { "path": "$.title" }, "text": { "path": "$.description" } } } },
            { "id": "agent", "brick": "agent", "from": ["fetch"], "input": "issue",
                "output": "findings", "record": { "key": "title" },
                "settings": { "instructions": instructions, "model": "haiku" } }
        ] });
        assert_eq!(self.definition(cx), expected);
        assert!(self.is_unsaved(cx));
        self.press("cmd-s", cx);
        assert!(!self.is_unsaved(cx));
        let names = self.look_at_workflows(cx, |it| {
            let workflows = it.list().items().iter();
            workflows.map(|it| it.name.clone()).collect::<Vec<_>>()
        });
        assert!(names.contains(&"Research".to_string()), "{names:?}");
    }

    /// Starts the workflow of the editor by the form.
    fn start_draft(&self, cx: &mut TestAppContext) -> RunId {
        self.click("start-draft", cx);
        assert_eq!(self.count_label("A run costs $1.00 at most.", cx), 1);
        // Without its input it does not begin, and the form says why.
        self.click("confirm-start", cx);
        assert_eq!(self.count("start-error", cx), 1);
        let busy = self.look_at_workflows(cx, Workflows::busy);
        assert_eq!(busy, [] as [workflow::BusyRun; 0]);
        self.fill("start/number", "5", cx);
        self.click("confirm-start", cx);
        assert_eq!(self.count("confirm-start", cx), 0);
        self.look_at_workflows(cx, |it| it.open_id().cloned())
            .unwrap()
    }
}

fn add_project<B: 'static>(
    test: &Test<B>,
    projects: &dyn project::Store,
    cx: &mut TestAppContext,
) {
    let cwd = test.read(cx, |state| state.workspace.clone().unwrap().cwd);
    projects.add(&cwd, "Orders", "").unwrap();
    test.draw(cx);
}

fn open_local(
    name: &str,
    world: &claude::World,
    cx: &mut TestAppContext,
) -> Test<LocalParts> {
    let folders = folders();
    let content = || json!({ "type": "string" });
    let texts = || json!({ "type": "array", "items": content() });
    for (name, properties, required) in [
        (
            "issue_ref",
            json!({ "number": { "type": "integer" } }),
            json!(["number"]),
        ),
        (
            "issue",
            json!({ "title": content(), "text": content(), "labels": texts() }),
            json!(["title", "text"]),
        ),
        (
            "findings",
            json!({ "title": content(), "findings": texts() }),
            json!(["title", "findings"]),
        ),
    ] {
        let schema = json!({ "type": "object", "properties": properties,
            "required": required });
        let path = folders.schemas.join(format!("{name}.json"));
        fs::write(path, schema.to_string()).unwrap();
    }
    let page = "---\ntitle: Findings\n---\n<Section title=\"Findings\">\n  <Table \
                query=\"select title as [Title] from findings where workspace = :workspace\" \
                />\n</Section>\n";
    fs::write(folders.pages.join("findings.mdx"), page).unwrap();
    let parts = LocalParts::new(open_store())
        .with_pages(folders)
        .unwrap()
        .with_claude(world.settings())
        .unwrap()
        .with_workflows()
        .unwrap();
    parts.workspaces().add(&world.cwd).unwrap();
    let test = open_again(capture_all_threads(name), parts, cx);
    add_project(&test, test.world.projects(), cx);
    test
}

#[gpui_kit::test]
fn a_workflow_is_put_together_and_run_in_the_mock(cx: &mut TestAppContext) {
    // Nothing else goes on in this workspace, so the window comes to rest.
    let test = open("workflow-made", 4, cx);
    add_project(&test, test.world.as_ref(), cx);
    test.put_together("https://a.example/issues/{{number}}", cx);
    let run = test.start_draft(cx);
    assert_eq!(test.count("stop-run", cx), 1);
    test.world.skip(Duration::from_secs(60));
    test.checked(cx);
    let state = test.look_at_workflows(cx, |it| it.open_run().unwrap().clone());
    assert_eq!((&state.id, state.state), (&run, State::Done));
    assert_eq!(state.input, Some(json!({ "number": 5 })));
    test.click(("node", 1usize), cx);
    assert_eq!(test.count("step-data", cx), 1);
    test.expect_rest(cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
async fn a_run_over_the_real_engine_ends_as_a_record_on_a_page(
    cx: &mut TestAppContext,
) {
    let world = claude::World::new();
    let test = open_local("workflow-real", &world, cx);
    test.put_together(&server(), cx);
    let run = test.start_draft(cx);
    // The page is open and fills itself.
    let scope = test.read(cx, |state| {
        page::Scope::Workspace(state.workspace.as_ref().unwrap().id.clone())
    });
    let page = Page {
        id: "findings.mdx".into(),
        title: "Findings".into(),
        icon: None,
        is_folder: false,
    };
    test.act(cx, |state, cx| state.open_page(scope, page, cx));
    test.settle(cx, |_, state, cx| table_of(state, cx) == 1)
        .await;
    test.wait_until(cx, |state, cx| {
        state
            .find_run(&run, cx)
            .is_some_and(|it| it.state == State::Done)
    })
    .await;

    test.act(cx, |state, cx| state.open_run(run.clone(), cx));
    let ended = test.look_at_workflows(cx, |it| it.open_run().unwrap().clone());
    let output = json!({ "title": "Crash", "findings": ["The cause"] });
    assert_eq!(ended.steps[1].output.as_ref(), Some(&output));
    let issue = json!({ "title": "The total is wrong",
        "text": "The discount is taken twice." });
    assert_eq!(ended.steps[0].output, Some(issue));
    let prompt = ended.steps[1].calls[0].prompt.as_deref().unwrap();
    assert!(prompt.contains("The discount is taken twice."), "{prompt}");
    test.click(("node", 1usize), cx);
    assert_eq!(test.count("step-data", cx), 1);
    test.expect_rest(cx);

    // The step before gives what the next one is tried with, here the run itself.
    let id = test.look_at_workflows(cx, |it| it.list().items()[0].id.clone());
    test.act(cx, |state, cx| state.edit_workflow(id, cx));
    test.click(("step", 0usize), cx);
    test.click("last-input", cx);
    test.click("try-step", cx);
    assert_eq!(test.count("trial-error", cx), 0);
    assert_eq!(test.count("trial", cx), 1);
    test.capture.expect_errors(&[]);
}

/// The step that is open or the first one.
fn first_key<B>(test: &Test<B>, cx: &TestAppContext) -> StepKey {
    test.read_with(cx, |state, cx| {
        let (_, draft) = state.active_draft(cx).unwrap();
        draft.steps().next().unwrap().0
    })
}

#[gpui_kit::test]
fn what_the_form_does_not_know_survives_a_save(cx: &mut TestAppContext) {
    let test = open("workflow-unknown", 0, cx);
    test.enlarge(cx);
    let workspace =
        test.read(cx, |state| state.workspace.as_ref().unwrap().id.clone());
    let definition = json!({ "name": "Odd", "steps": [{
        "id": "send", "brick": "fetch", "output": "note", "description": "Sends",
        "settings": {
            "url": "https://a.example", "method": "POST",
            "headers": { "X-Token": { "variable": "TOKEN", "prefix": "Bearer " }, "X-A": "" },
            "body": { "deep": [1, null, { "a": "{{b}}" }], "text": "line\nline" }
        }
    }] });
    // A name in the body that no input has is a problem, so it is another text.
    let mut definition = definition;
    definition["steps"][0]["settings"]["body"]["deep"][2]["a"] = json!("{b}");
    let id = test.world.save(&workspace, None, &definition).unwrap();
    test.act(cx, |state, cx| state.edit_workflow(id.clone(), cx));
    test.click(("step", 0usize), cx);
    test.fill("settings/seconds", "20", cx);
    test.fill("workflow-description", "New", cx);
    test.click("save-workflow", cx);
    definition["description"] = json!("New");
    definition["steps"][0]["settings"]["seconds"] = json!(20);
    let saved = test.world.definition(&id).unwrap();
    assert_eq!(saved, definition);

    // Text that is no JSON is not saved in place of what was there.
    test.fill("settings/body", "{ \"deep\": ", cx);
    assert_eq!(test.count(super::workflows::id("settings/body!"), cx), 1);
    assert!(test.is_unsaved(cx));
    test.click("save-workflow", cx);
    assert!(test.is_unsaved(cx));
    assert_eq!(test.world.definition(&id).unwrap(), definition);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn an_unsaved_workflow_is_asked_about(cx: &mut TestAppContext) {
    let test = open("workflow-unsaved", 4, cx);
    test.enlarge(cx);
    let tabs = |cx: &TestAppContext| test.read(cx, |state| state.tabs.len());
    // One that nobody has written into is closed at once.
    test.act(cx, window::WindowState::new_workflow);
    test.run(CloseTab, cx);
    assert_eq!(tabs(cx), 0);

    test.act(cx, window::WindowState::new_workflow);
    test.fill("workflow-name", "Notes", cx);
    assert_eq!(test.count(("unsaved", 0usize), cx), 1);
    test.run(CloseTab, cx);
    assert_eq!(test.count_label("Save Notes before it is closed?", cx), 1);
    test.click("cancel-close", cx);
    assert_eq!(tabs(cx), 1);
    // It has no step, so it cannot be saved, and stays open.
    test.run(CloseTab, cx);
    test.click("save-files", cx);
    assert_eq!(tabs(cx), 1);

    test.choose_item(
        "add-step",
        "fetch: Asks a server and takes parts of its answer",
        cx,
    );
    test.choose_item("step-output", "note", cx);
    test.fill("settings/url", "https://a.example", cx);
    test.run(CloseTab, cx);
    test.click("save-files", cx);
    assert_eq!(tabs(cx), 0);
    let workflow = test.look_at_workflows(cx, |it| {
        let mut workflows = it.list().items().iter();
        workflows.find(|it| it.name == "Notes").unwrap().id.clone()
    });

    // The window asks too, and another workspace only leaves it as it is.
    test.act(cx, |state, cx| state.edit_workflow(workflow.clone(), cx));
    test.fill("workflow-name", "Other", cx);
    test.act(cx, |state, cx| assert!(!state.close_window(cx)));
    test.click("cancel-close", cx);
    let go_to = |index: usize, cx: &mut TestAppContext| {
        test.act(cx, |state, cx| {
            let next = state.workspaces(cx).items()[index].clone();
            state.select_workspace(next, cx);
        });
    };
    go_to(3, cx);
    assert_eq!((tabs(cx), test.count("discard-files", cx)), (0, 0));
    test.act(cx, |state, cx| assert!(!state.close_window(cx)));
    assert_eq!(
        test.count_label("Save Other in gpui before it is closed?", cx),
        1
    );
    test.click("cancel-close", cx);
    go_to(4, cx);
    assert_eq!(test.definition(cx)["name"], "Other");
    test.run(CloseTab, cx);
    test.click("discard-files", cx);
    assert_eq!(tabs(cx), 0);
    let kept = test.world.definition(&workflow).unwrap();
    assert_eq!(kept["name"], "Notes");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn steps_are_moved_copied_and_removed(cx: &mut TestAppContext) {
    let test = open("workflow-steps", 0, cx);
    test.enlarge(cx);
    let context = WorkflowId::new("context");
    test.act(cx, |state, cx| state.open_workflow(context.clone(), cx));
    test.click("copy-workflow", cx);
    let ids = |cx: &TestAppContext| {
        let definition = test.definition(cx);
        let steps = definition["steps"].as_array().unwrap().iter();
        steps
            .map(|it| it["id"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let before = ids(cx);
    assert_eq!(test.definition(cx)["name"], "Context copy");
    let first = first_key(&test, cx);
    test.click(("step-down", 0usize), cx);
    let after = ids(cx);
    assert_eq!((&after[0], &after[1]), (&before[1], &before[0]));
    test.click(("remove-step", 1usize), cx);
    assert!(test.read_with(cx, |state, cx| {
        state.active_draft(cx).unwrap().1.step(first).is_none()
    }));
    // Nobody waits for it any more.
    assert!(
        !test
            .definition(cx)
            .to_string()
            .contains("\"from\":[\"context\"]")
    );
    test.checked(cx);
    test.press("cmd-s", cx);
    assert!(!test.is_unsaved(cx));
    test.capture.expect_errors(&[]);

    // A removed workflow leaves its runs, and what is open of it.
    test.act(cx, |state, cx| state.open_workflow(context.clone(), cx));
    test.click("remove-workflow", cx);
    test.click_label("Remove", cx);
    assert!(test.look_at_workflows(cx, |it| it.find(&context).is_none()));
    let run = test.look_at_workflows(cx, |it| {
        let mut runs = it.runs().items().iter();
        runs.find(|it| it.workflow.id == context)
            .unwrap()
            .id
            .clone()
    });
    test.act(cx, |state, cx| state.open_run(run, cx));
    assert_eq!(test.count(("node", 0usize), cx), 1);
    assert_eq!(test.count("start-run", cx), 0);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_run_that_goes_on_is_asked_about_before_the_end(cx: &mut TestAppContext) {
    let test = open("workflow-quit", 0, cx);
    test.enlarge(cx);
    for (_, thread) in Conversations::busy(test.world.as_ref()) {
        Conversations::stop(test.world.as_ref(), &thread.id).unwrap();
    }
    let statics = WorkflowId::new("statics");
    test.act(cx, |state, cx| state.open_workflow(statics, cx));
    test.click("start-run", cx);
    test.click("confirm-start", cx);
    test.act(cx, |state, cx| assert!(!state.close_window(cx)));
    assert_eq!(
        test.count_label("Stop the workflow Statics and close?", cx),
        1
    );
    test.click("cancel-close", cx);
    assert!(test.look_at_workflows(cx, |it| it.running().is_some()));
    // Another workspace does not end it.
    test.act(cx, |state, cx| {
        let next = state.workspaces(cx).items()[4].clone();
        state.select_workspace(next, cx);
    });
    assert!(test.read(cx, |state| state.question.is_none()));

    // It ends out of sight, and is told of.
    let told = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let told = told.clone();
        cx.subscribe(&test.state, move |_, notice: &Notice, _| {
            told.borrow_mut().push(notice.title.clone());
        })
        .detach();
    });
    test.world.skip(Duration::from_secs(600));
    test.checked(cx);
    assert!(told.borrow().contains(&"Statics is done".to_string()));
    test.act(cx, |state, cx| assert!(state.close_window(cx)));
    test.capture.expect_errors(&[]);
}

impl<B: 'static> Test<B> {
    /// Looks for a page in the field and takes it.
    fn choose_page(
        &self,
        field: &str,
        words: &str,
        page: &str,
        cx: &mut TestAppContext,
    ) {
        self.click(id(field), cx);
        self.write(words, cx);
        cx.executor().advance_clock(Duration::from_millis(300));
        self.draw(cx);
        assert_eq!(self.count_label(page, cx), 1, "{page}");
        self.click_label(page, cx);
    }
}

const REVIEW: &str = r#"json {"title":"Review","findings":[]}"#;

/// A workflow that takes a page, as somebody has saved it.
pub fn review() -> Value {
    json!({ "name": "Code review", "input": "asked", "steps": [{
        "id": "review", "brick": "agent", "from": ["run"], "input": "asked",
        "output": "findings", "settings": { "instructions": REVIEW, "model": "haiku" }
    }] })
}

#[gpui_kit::test]
fn a_page_is_chosen_before_the_start(cx: &mut TestAppContext) {
    let test = open("workflow-page", 0, cx);
    test.enlarge(cx);
    let workspace =
        test.read(cx, |state| state.workspace.as_ref().unwrap().id.clone());
    let workflow = test.world.save(&workspace, None, &review()).unwrap();
    test.act(cx, |state, cx| {
        let workflows = state.workflows().unwrap().clone();
        workflows.update(cx, |it, cx| it.show(Some(workspace.clone()), cx));
    });
    test.act(cx, |state, cx| state.ask_to_start(workflow.clone(), cx));
    test.click("confirm-start", cx);
    assert_eq!(test.count("start-error", cx), 1);

    test.choose_page("start/page", "acp findings", "Remove ACP: Findings", cx);
    // It can go away before the start.
    let scope = test.read_with(cx, |state, cx| {
        let mut projects = state.projects(cx).items().iter();
        let project = projects.find(|it| it.name == "Remove ACP").unwrap();
        page::Scope::Project(project.id.clone())
    });
    let broken = "<List query=\"select * from nowhere\"/>";
    test.world
        .write_template(&scope, "findings.mdx", Some(broken))
        .unwrap();
    test.click("confirm-start", cx);
    let why = "The run cannot be given projects/Remove ACP/findings.mdx: no such table: nowhere";
    assert_eq!(test.count_label(why, cx), 1);
    assert_eq!(test.look_at_workflows(cx, Workflows::busy).len(), 0);
    test.world
        .write_template(&scope, "findings.mdx", Some("All is well"))
        .unwrap();
    test.draw(cx);
    test.click("confirm-start", cx);
    test.checked(cx);
    assert_eq!(test.count("confirm-start", cx), 0);
    let input =
        test.look_at_workflows(cx, |it| it.open_run().unwrap().input.clone());
    let expected = json!({ "page": "projects/Remove ACP/findings.mdx" });
    assert_eq!(input, Some(expected));
    test.capture.expect_errors(&[]);
}

/// A workflow from when a run had a project.
#[gpui_kit::test]
fn the_page_of_a_context_has_to_name_its_project(cx: &mut TestAppContext) {
    let test = open("workflow-context", 0, cx);
    test.enlarge(cx);
    let workspace =
        test.read(cx, |state| state.workspace.as_ref().unwrap().id.clone());
    let mut definition = review();
    definition["steps"][0]["settings"]["context"] =
        json!([{ "page": "projects/Remove ACP/task.mdx" }]);
    let workflow = test.world.save(&workspace, None, &definition).unwrap();
    test.act(cx, |state, cx| state.edit_workflow(workflow.clone(), cx));
    test.act(cx, |state, cx| {
        let (number, draft) = state.active_draft(cx).unwrap();
        let (key, step) = draft.steps().next().unwrap();
        let mut settings = step["settings"].clone();
        settings["context"][0]["page"] = json!("projects/findings.mdx");
        let change = workflow::Change::SetStep(key, "settings", Some(settings));
        let workflows = state.workflows().unwrap().clone();
        workflows.update(cx, |it, cx| it.write(number, change, cx));
    });
    test.click(("step", 0usize), cx);
    test.checked(cx);
    let at_field = "settings/context/0/page!";
    assert_eq!(test.count(id(at_field), cx), 1);
    assert_eq!(
        test.count_label("projects/findings.mdx", cx),
        0,
        "only its text"
    );
    test.click("save-workflow", cx);
    assert!(test.is_unsaved(cx));
    assert_eq!(test.world.definition(&workflow).unwrap(), definition);

    test.choose_page(
        "settings/context/0/page",
        "remove findings",
        "Remove ACP: Findings",
        cx,
    );
    test.checked(cx);
    assert_eq!(test.count(id(at_field), cx), 0);
    // The button is under what the window has told of the first try.
    test.press("cmd-s", cx);
    assert!(!test.is_unsaved(cx));
    definition["steps"][0]["settings"]["context"][0]["page"] =
        json!("projects/Remove ACP/findings.mdx");
    assert_eq!(test.world.definition(&workflow).unwrap(), definition);
}
