//! The pages of a project, which the fake bridge makes: finding and opening them, following their
//! links, and what a page does when it changes, has a problem or cannot be shown.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::{
    driver::{Fixture, Lapce, bounds, count_nodes, find_node, has_node, logged},
    tests::open_confirmed,
};

/// The fake bridge, built with the tests.
const FAKE_BRIDGE: &str = env!("CARGO_BIN_EXE_lapce_fake_bridge");

const SERVER_TAB: &str = "Tab \"Server\"";
const STORAGE_TAB: &str = "Tab \"Storage\"";

/// A project with pages, and the file the fake bridge answers from.
pub struct Project {
    pub fixture: Fixture,
    docs: PathBuf,
    pub log: PathBuf,
    pub answers: Value,
    /// Pages beside those every project has.
    pub more: Vec<Value>,
}

pub fn page(fixture: &Fixture, route: &str, title: &str, blocks: Value) -> Value {
    json!({
        "route": route,
        "title": title,
        "source": source(fixture, route),
        "frontmatter": {"title": title},
        "blocks": blocks,
        "problems": [],
    })
}

fn source(fixture: &Fixture, route: &str) -> PathBuf {
    fixture.workspace().join(format!("assets/docs{route}.mdx"))
}

pub fn text(text: &str) -> Value {
    json!({"type": "markdown", "text": text})
}

/// The blocks of the page `/server`, long enough to scroll, with `ports` as its last section.
pub fn server_blocks(ports: &str) -> Value {
    let filler = |name: &str| {
        let lines: String =
            (1..=40).map(|n| format!("{name} line {n}.\n\n")).collect();
        text(&lines)
    };
    json!([
        text(
            "See [storage](/server/storage), [ports](#ports) and [nowhere](/no/such)."
        ),
        filler("First"),
        text(&format!("## Ports\n\n{ports}")),
        filler("Last"),
    ])
}

impl Project {
    pub fn new() -> Self {
        Self::with_services("agent,docs,workflow")
    }

    fn with_services(services: &str) -> Self {
        let fixture = Fixture::new()
            .file("a.txt", "plain text\n")
            .file("notes.md", "# Notes\n\nSee [the server](/server).\n")
            .file("assets/docs/server.mdx", "one\ntwo\nthree\nfour\n")
            .file("assets/docs/server/storage.mdx", "The source of storage\n");
        let docs = fixture.profile().join("docs.json");
        let log = fixture.profile().join("requests.log");
        let fixture = fixture.settings(&format!(
            "[bridge]\ncommand = '{FAKE_BRIDGE}'\nargs = ['--docs', '{}', '--log', '{}', \
             '--services', '{services}']\n",
            docs.display(),
            log.display(),
        ));
        let project = Self {
            fixture,
            docs,
            log,
            answers: json!({}),
            more: Vec::new(),
        };
        let server = project.server(server_blocks("The port is 80."));
        project.write(server);
        project
    }

    pub fn server(&self, blocks: Value) -> Value {
        page(&self.fixture, "/server", "Server", blocks)
    }

    /// Writes the pages with this one for `/server`.
    pub fn write(&self, server: Value) {
        let storage = page(
            &self.fixture,
            "/server/storage",
            "Storage",
            json!([
                text("Data are in SQLite. Back to [ports](../server.mdx#ports)."),
                {"type": "map"},
                {"type": "action", "label": "Rebuild", "method": "docs/build",
                 "params": {"all": true}, "confirm": "Rebuild all pages?"},
                {"type": "action", "label": "Ask the agent", "method": "agent/prompt", "params": {}},
            ]),
        );
        let mut for_agents = storage.clone();
        for_agents["blocks"] = json!([text("Read the schema.")]);
        let info = |route: &str, title: &str, template: Option<&str>| {
            let mut info = json!({
                "route": route, "title": title, "source": source(&self.fixture, route),
                "description": format!("About {title}"),
            });
            if let Some(template) = template {
                info["template"] = template.into();
            }
            info
        };
        let mut pages = vec![
            info("/server", server["title"].as_str().unwrap(), None),
            info("/server/storage", "Storage", None),
            info("/tasks", "Tasks", None),
        ];
        pages.extend((1..=200).map(|n| {
            info(
                &format!("/tasks/SHOP-{n}"),
                &format!("SHOP-{n} Task"),
                Some("/tasks/[key]"),
            )
        }));
        let mut docs = json!({
            "render": {
                "/server": {"humans": server},
                "/server/storage": {"humans": storage, "agents": for_agents},
            },
            "answers": self.answers,
        });
        for page in &self.more {
            let route = page["route"].as_str().unwrap();
            pages.push(info(route, page["title"].as_str().unwrap(), None));
            docs["render"][route] = json!({"humans": page});
        }
        docs["pages"] = pages.into();
        std::fs::write(&self.docs, docs.to_string()).unwrap();
    }

    pub fn start(&self) -> Lapce {
        let mut lapce = Lapce::start(self.fixture.clone());
        lapce.settle();
        // Room for the page.
        if has_node(&lapce.snapshot(), "Button \"Toggle Bottom Panel\" checked") {
            lapce.click_node("Button \"Toggle Bottom Panel\"");
            lapce.settle();
        }
        lapce
    }

    /// How many requests of `method` have come.
    pub fn requests(&self, method: &str) -> usize {
        let log = std::fs::read_to_string(&self.log).unwrap_or_default();
        log.lines()
            .filter(|line| line.contains(&format!("\"method\":\"{method}\"")))
            .count()
    }
}

/// Opens a page from the palette by what is typed.
pub fn open_page(lapce: &mut Lapce, typed: &str) {
    lapce.run_command("Open Page");
    lapce.wait_for("the pages in the palette", |o| {
        o.contains("Storage, /server/storage")
    });
    lapce.type_text(typed);
    lapce.settle();
    lapce.press_key("Enter", &[]);
    lapce.settle();
}

fn top_of(outline: &str, node: &str) -> Option<f64> {
    find_node(outline, node)
        .and_then(bounds)
        .map(|(_, y, ..)| y)
}

/// Whether the heading of the last section is at the top of the page.
fn is_at_ports(outline: &str) -> bool {
    let bar = top_of(outline, "Button \"Reload Page\"").unwrap();
    top_of(outline, "Heading \"Ports\"")
        .is_some_and(|top| top > bar && top < bar + 80.0)
}

pub fn a_page_opens_from_the_palette_and_its_links_lead_on_in_its_tab() {
    let project = Project::new();
    let mut lapce = project.start();
    assert_eq!(
        project.requests("docs/pages"),
        0,
        "nobody needs the pages yet"
    );
    // No editor is open.
    open_page(&mut lapce, "server");
    let outline = lapce.wait_for("the page", |o| {
        has_node(o, SERVER_TAB) && has_node(o, "Heading \"Server\"")
    });
    assert!(has_node(&outline, "Group \"Server\""), "{outline}");
    assert!(outline.contains("/server"), "the route: {outline}");

    // An anchor scrolls, and is a stop to go back from.
    lapce.click_node("Link \"ports\"");
    lapce.wait_for("the section", is_at_ports);
    lapce.click_node("Button \"Back\"");
    lapce.wait_for("the start", |o| {
        !is_at_ports(o) && has_node(o, "Link \"storage\"")
    });

    // A route shows in the same tab.
    lapce.click_node("Link \"storage\"");
    let outline = lapce.wait_for("the page of the link", |o| {
        has_node(o, STORAGE_TAB) && has_node(o, "Heading \"Storage\"")
    });
    assert!(!has_node(&outline, SERVER_TAB), "{outline}");
    // A link to the source of a page leads to the page, at the anchor.
    lapce.click_node("Link \"ports\"");
    lapce.wait_for("the section of the other page", |o| {
        has_node(o, SERVER_TAB) && is_at_ports(o)
    });

    // Back by the keys, forward by them, back by the button of the mouse.
    let (back, forward): (&[&str], _) = if cfg!(target_os = "macos") {
        (&["["], "]")
    } else {
        (&["ArrowLeft"], "ArrowRight")
    };
    let modifier = if cfg!(target_os = "macos") {
        "meta"
    } else {
        "alt"
    };
    lapce.press_key(back[0], &[modifier]);
    lapce.wait_for("back at storage", |o| has_node(o, STORAGE_TAB));
    lapce.press_key(forward, &[modifier]);
    lapce.wait_for("forward again, where it was", |o| {
        has_node(o, SERVER_TAB) && is_at_ports(o)
    });
    let (x, y, w, h) = lapce.node_bounds("Group \"Server\"");
    lapce.click_at_with("back", x + w / 2.0, y + h - 20.0);
    lapce.wait_for("back by the mouse", |o| has_node(o, STORAGE_TAB));
}

pub fn a_page_has_one_tab_and_a_link_can_have_its_own() {
    let project = Project::new();
    let mut lapce = project.start();
    open_page(&mut lapce, "server");
    lapce.wait_for("the page", |o| has_node(o, "Link \"storage\""));
    // Found by the description too, and not opened twice.
    open_page(&mut lapce, "About Server");
    let outline = lapce.snapshot();
    assert_eq!(count_nodes(&outline, SERVER_TAB), 1, "{outline}");

    let (x, y, w, h) = lapce.node_bounds("Link \"storage\"");
    let held = if cfg!(target_os = "macos") {
        "meta"
    } else {
        "ctrl"
    };
    lapce.click_at_holding("primary", &[held], x + w / 2.0, y + h / 2.0);
    let outline = lapce.wait_for("a tab for the link", |o| {
        has_node(o, STORAGE_TAB) && has_node(o, "Heading \"Storage\"")
    });
    assert!(has_node(&outline, SERVER_TAB), "{outline}");

    // They are there again after a restart, with their titles.
    drop(lapce);
    let mut lapce = project.start();
    lapce.wait_for("the pages again", |o| {
        has_node(o, SERVER_TAB)
            && has_node(o, STORAGE_TAB)
            && has_node(o, "Heading \"Storage\"")
    });
}

pub fn pages_end_with_their_tab_and_their_window() {
    let project = Project::new();
    let mut lapce = project.start();
    lapce.click_panel_switcher("Pages");
    lapce.wait_for("the pages", |o| has_node(o, "TreeItem \"Server\""));
    open_page(&mut lapce, "server");
    lapce.wait_for("the page", |o| has_node(o, "Link \"storage\""));
    // Nothing that reads their state outlives it; the driver fails the test otherwise.
    lapce.run_command("Reload Window");
    lapce.wait_for("the page again", |o| {
        has_node(o, SERVER_TAB) && has_node(o, "Link \"storage\"")
    });
    lapce.click_node("Link \"storage\"");
    lapce.wait_for("the other page", |o| has_node(o, "Heading \"Storage\""));
    // The last tab goes with its group.
    lapce.press_command_key("w", &[]);
    lapce.wait_for("no page", |o| !has_node(o, STORAGE_TAB));

    open_page(&mut lapce, "server");
    lapce.wait_for("a page once more", |o| has_node(o, SERVER_TAB));
    lapce.click_node("Button \"Open Source to the Side\"");
    lapce.wait_for("the source", |o| has_node(o, "Tab \"server.mdx\""));
    lapce.click_node("Button \"Toggle Markdown Preview\"");
    lapce.wait_for("only the source", |o| !has_node(o, SERVER_TAB));
    lapce.run_command("Reload Window");
    lapce.wait_for("the source again", |o| has_node(o, "Tab \"server.mdx\""));
}

pub fn an_open_page_follows_its_source() {
    let project = Project::new();
    let mut lapce = project.start();
    open_page(&mut lapce, "server");
    lapce.wait_for("the page", |o| has_node(o, "Link \"ports\""));
    lapce.click_node("Link \"ports\"");
    lapce.wait_for("the section", is_at_ports);

    project.write(project.server(server_blocks("The port is 8080.")));
    let outline =
        lapce.wait_for("the new text", |o| o.contains("The port is 8080."));
    assert!(is_at_ports(&outline), "the place stays: {outline}");
    assert!(!outline.contains("The port is 80."), "{outline}");

    // A problem: the page stays as it was, and the problem leads to the source.
    let mut broken = project.server(json!([]));
    broken["problems"] = json!([{
        "source": source(&project.fixture, "/server"), "line": 3,
        "message": "Unknown component <Prices>",
    }]);
    project.write(broken);
    let outline =
        lapce.wait_for("the problem", |o| o.contains("Unknown component <Prices>"));
    assert!(outline.contains("The port is 8080."), "{outline}");
    lapce.click_node("Link \"server.mdx:3\"");
    lapce.wait_for("the source beside the page", |o| {
        has_node(o, "Tab \"server.mdx\"") && has_node(o, SERVER_TAB)
    });
    let outline =
        lapce.wait_for("the line of the problem", |o| o.contains("Ln 3, Col 1"));
    assert_eq!(count_nodes(&outline, "TabList"), 2, "{outline}");

    // A new title goes to the tab.
    let mut fixed = project.server(server_blocks("The port is 443."));
    fixed["title"] = "Servers".into();
    project.write(fixed);
    let outline = lapce.wait_for("the page without the problem", |o| {
        o.contains("The port is 443.") && has_node(o, "Tab \"Servers\"")
    });
    assert!(!outline.contains("Unknown component"), "{outline}");
}

pub fn a_page_shows_what_agents_get_and_opens_its_source() {
    let project = Project::new();
    let mut lapce = project.start();
    open_page(&mut lapce, "storage");
    let outline =
        lapce.wait_for("the page for people", |o| o.contains("Data are in SQLite."));
    assert!(outline.contains("map"), "a block nobody knows: {outline}");
    lapce.click_node("Button \"Agents\"");
    let outline =
        lapce.wait_for("the page for agents", |o| o.contains("Read the schema."));
    assert!(!outline.contains("Data are in SQLite."), "{outline}");
    lapce.click_node("Button \"Humans\"");
    lapce.wait_for("the page for people again", |o| {
        o.contains("Data are in SQLite.")
    });

    lapce.click_node("Button \"Open Source to the Side\"");
    let outline = lapce.wait_for("the source", |o| {
        has_node(o, "MultilineTextInput value=\"The source of storage")
    });
    assert!(has_node(&outline, "Heading \"Storage\""), "{outline}");
    assert_eq!(count_nodes(&outline, "TabList"), 2, "{outline}");
    // The button of the source closes the page and shows it again.
    lapce.click_node("Button \"Toggle Markdown Preview\"");
    lapce.wait_for("no page", |o| !has_node(o, STORAGE_TAB));
    lapce.click_node("Button \"Toggle Markdown Preview\"");
    let outline = lapce.wait_for("the page again", |o| {
        has_node(o, STORAGE_TAB) && has_node(o, "Heading \"Storage\"")
    });
    assert!(!outline.contains("Preview storage.mdx"), "{outline}");
}

pub fn an_action_of_a_page_asks_first_and_tells_what_went_wrong() {
    let mut project = Project::new();
    let mut lapce = project.start();
    open_page(&mut lapce, "storage");
    lapce.wait_for("the page", |o| has_node(o, "Button \"Rebuild\""));

    lapce.click_node("Button \"Rebuild\"");
    lapce.wait_for("the question", |o| {
        has_node(o, "AlertDialog \"Rebuild all pages?\"")
    });
    lapce.click_node("Label value=\"Cancel\"");
    lapce.wait_for("no question", |o| !has_node(o, "AlertDialog"));
    assert_eq!(project.requests("docs/build"), 0);

    // The button is free again, and busy until the answer.
    project.answers = json!({"docs/build": "wait"});
    project.write(project.server(json!([])));
    lapce.click_node("Button \"Rebuild\"");
    lapce.wait_for("the question again", |o| has_node(o, "AlertDialog"));
    let button = lapce.snapshot();
    let (x, y, w, h) = button
        .lines()
        .skip_while(|line| !line.contains("AlertDialog"))
        .find(|line| line.contains("\"Rebuild\""))
        .and_then(bounds)
        .unwrap_or_else(|| panic!("no button in the question: {button}"));
    lapce.click_at(x + w / 2.0, y + h / 2.0);
    lapce.wait_for("the busy button", |o| o.contains("Rebuild\u{2026}"));
    let log = std::fs::read_to_string(&project.log).unwrap();
    assert!(log.contains("\"params\":{\"all\":true}"), "{log}");
    project.answers = json!({
        "docs/build": {"error": {"code": -32000, "message": "The disk is full"}},
    });
    project.write(project.server(json!([])));
    let outline =
        lapce.wait_for("why it failed", |o| o.contains("The disk is full"));
    assert!(!outline.contains("Rebuild\u{2026}"), "{outline}");

    // A page does not reach the agent.
    lapce.scroll_into_view("Button \"Ask the agent\"");
    lapce.settle();
    lapce.click_node("Button \"Ask the agent\"");
    lapce.wait_for("the refusal", |o| {
        o.contains("A page may not ask for \u{201c}agent/prompt\u{201d}.")
    });
    assert_eq!(project.requests("agent/prompt"), 0);
}

pub fn a_page_saves_a_comment_as_an_example() {
    const METHOD: &str = "workflow/saveExample";
    const REFUSAL: &str = "The draft is not approved";
    let mut project = Project::new();
    project.answers = json!({
        METHOD: {"error": {"code": -32002, "message": REFUSAL}},
    });
    let page = |project: &Project| {
        project.server(json!([
            {"type": "action", "label": "Save as example", "method": METHOD,
             "params": {"run": "run-6", "draft": "draft-1"}},
        ]))
    };
    project.write(page(&project));
    let mut lapce = project.start();
    open_page(&mut lapce, "server");
    let button = "Button \"Save as example\"";
    lapce.wait_for("the page", |o| has_node(o, button));
    lapce.scroll_into_view(button);
    lapce.settle();
    lapce.click_node(button);
    let outline = lapce.wait_for("the refusal", |o| o.contains(REFUSAL));
    let top = |node: &str| {
        let (_, y, _, height) = find_node(&outline, node)
            .and_then(bounds)
            .unwrap_or_else(|| panic!("no {node}:\n{outline}"));
        (y, y + height)
    };
    let (_, under_button) = top(button);
    let (refusal, _) = top(&format!("Alert value=\"{REFUSAL}"));
    assert!(
        (0.0..30.0).contains(&(refusal - under_button)),
        "it is told at the button:\n{outline}"
    );
    let log = std::fs::read_to_string(&project.log).unwrap();
    let request = log.lines().find(|line| line.contains(METHOD)).unwrap();
    let request: Value = serde_json::from_str(request).unwrap();
    assert_eq!(
        request["params"],
        json!({"run": "run-6", "draft": "draft-1"})
    );

    project.answers = json!({METHOD: {"result": {}}});
    project.write(page(&project));
    lapce.click_node(button);
    lapce.wait_for("no refusal", |o| {
        has_node(o, button) && !o.contains(REFUSAL)
    });
    assert_eq!(project.requests(METHOD), 2);
}

pub fn the_pages_panel_is_a_tree_of_routes() {
    let project = Project::new();
    let mut lapce = project.start();
    lapce.click_panel_switcher("Pages");
    let outline = lapce.wait_for("the pages", |o| {
        has_node(o, "TreeItem \"Server\"") && has_node(o, "TreeItem \"Storage\"")
    });
    assert!(has_node(&outline, "TreeItem \"Tasks\""), "{outline}");
    assert!(!outline.contains("SHOP-1 Task"), "folded: {outline}");

    lapce.click_node("TreeItem \"Server\"");
    lapce.wait_for("the page", |o| has_node(o, SERVER_TAB));
    // The tab goes on to the next one.
    lapce.click_node("TreeItem \"Storage\"");
    let outline = lapce.wait_for("the other page", |o| has_node(o, STORAGE_TAB));
    assert!(!has_node(&outline, SERVER_TAB), "{outline}");

    // The arrow of the tasks shows them.
    let (x, y, _, h) = lapce.node_bounds("TreeItem \"Tasks\"");
    lapce.click_at(x + 18.0, y + h / 2.0);
    let outline = lapce.wait_for("the tasks", |o| o.contains("SHOP-1 Task"));
    assert!(has_node(&outline, STORAGE_TAB), "nothing opened: {outline}");
    assert_eq!(project.requests("docs/pages"), 1);
}

pub fn a_page_that_cannot_be_shown_says_why() {
    let project = Project::new();
    let mut lapce = project.start();
    open_page(&mut lapce, "server");
    lapce.wait_for("the page", |o| has_node(o, "Link \"nowhere\""));
    lapce.click_node("Link \"nowhere\"");
    let outline = lapce.wait_for("no such page", |o| {
        o.contains("There is no such page")
            && o.contains("There is no page /no/such")
    });
    assert!(has_node(&outline, "Button \"Try Again\""), "{outline}");

    // The same tab with a bridge that has no pages, and without a bridge.
    lapce.click_node("Button \"Back\"");
    lapce.wait_for("the page again", |o| has_node(o, SERVER_TAB));
    drop(lapce);
    let mut project = project;
    project.fixture = project.fixture.only_settings(&format!(
        "[bridge]\ncommand = '{FAKE_BRIDGE}'\nargs = ['--services', 'agent']\n"
    ));
    let mut lapce = project.start();
    let outline = lapce.wait_for("a project without pages", |o| {
        o.contains("This project has no pages")
    });
    assert!(!has_node(&outline, "Button \"Pages\""), "{outline}");
    drop(lapce);

    project.fixture = project.fixture.only_settings("");
    let mut lapce = project.start();
    let outline =
        lapce.wait_for("no bridge", |o| o.contains("The bridge is not set up"));
    assert!(
        has_node(&outline, "Button \"Open Settings File\""),
        "{outline}"
    );
    assert!(!has_node(&outline, "Button \"Pages\""), "{outline}");
    // Without a bridge the source of a page has the preview of its text.
    lapce.click_node("Button \"Open Source\"");
    lapce.wait_for("the source", |o| has_node(o, "Tab \"server.mdx\""));
    lapce.run_command("Open Markdown Preview");
    lapce.wait_for("its preview", |o| has_node(o, "Tab \"Preview server.mdx\""));
    lapce.run_command("Open Page");
    lapce.wait_for("what is missing", |o| {
        o.contains("Set its command in the settings")
    });
}

pub fn a_page_tells_when_the_bridge_has_ended() {
    let mut project = Project::new();
    let mut lapce = project.start();
    open_page(&mut lapce, "storage");
    lapce.wait_for("the page", |o| has_node(o, "Button \"Rebuild\""));
    // The fake bridge cannot read this, and ends.
    std::fs::remove_file(&project.docs).unwrap();
    lapce.click_node("Button \"Reload Page\"");
    let outline = lapce.wait_for("the end of the bridge", |o| {
        o.contains("The bridge did not answer")
    });
    assert!(outline.contains("Data are in SQLite."), "{outline}");

    project.answers = json!({});
    project.write(project.server(json!([])));
    lapce.click_node("Button \"Try Again\"");
    let outline = lapce.wait_for("the page without a notice", |o| {
        !o.contains("The bridge did not answer") && !o.contains("Loading the page")
    });
    assert!(!outline.contains("The bridge has ended"), "{outline}");
    assert!(!logged(project.fixture.profile()).contains(" ERROR "));
}

pub fn a_document_leads_to_a_page_and_back() {
    let project = Project::new();
    let mut lapce = project.start();
    open_confirmed(&mut lapce, "notes.md");
    // The list of the pages is known once the panel has shown.
    lapce.click_panel_switcher("Pages");
    lapce.wait_for("the pages", |o| has_node(o, "TreeItem \"Server\""));
    lapce.focus_editor();
    lapce.run_command("Open Markdown Preview");
    let outline =
        lapce.wait_for("the preview", |o| has_node(o, "Link \"the server\""));
    assert!(!has_node(&outline, "Button \"Back\""), "{outline}");
    lapce.click_node("Link \"the server\"");
    let outline = lapce.wait_for("the page in its tab", |o| {
        has_node(o, SERVER_TAB) && has_node(o, "Heading \"Server\"")
    });
    assert!(!has_node(&outline, "Tab \"Preview notes.md\""), "{outline}");
    lapce.click_node("Button \"Back\"");
    lapce.wait_for("the document again", |o| {
        has_node(o, "Tab \"Preview notes.md\"") && has_node(o, "Heading \"Notes\"")
    });
}
