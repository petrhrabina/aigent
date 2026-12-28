//! What a page is made of beside text, routes that are not plain, and pages that come and go.

use serde_json::{Value, json};

use crate::{
    driver::{Lapce, bounds, count_nodes, find_node, has_node, nodes},
    pages::{Project, open_page, page, server_blocks, text},
    tests::{move_pointer, turn_wheel},
};

/// A project with the page `/blocks` made of `blocks`, which is shown.
fn shown(blocks: Value) -> (Project, Lapce) {
    let mut project = Project::new();
    project
        .more
        .push(page(&project.fixture, "/blocks", "Blocks", blocks));
    project.write(project.server(json!([])));
    let mut lapce = project.start();
    open_page(&mut lapce, "/blocks");
    lapce.wait_for("the page", |o| has_node(o, "Heading \"Blocks\""));
    (project, lapce)
}

fn points_at_a_chart(kind: &str) {
    let (_project, mut lapce) = shown(json!([{
        "type": "chart", "kind": kind, "title": "Orders", "unit": "ks",
        "labels": ["May", "June", "July"],
        "series": [
            {"name": "Shop", "values": [120.0, 340.0, 210.0]},
            {"name": "Partners", "values": [15.0, 25.0, 35.0]},
        ],
    }]));
    let outline = lapce.snapshot();
    assert!(has_node(&outline, "Figure \"Orders"), "{outline}");
    assert!(outline.contains("Partners"), "the legend: {outline}");
    let is_told = |outline: &str| {
        nodes(outline).any(|node| {
            node.starts_with("Label") && node.contains("340") && node.contains("25")
        })
    };
    assert!(!is_told(&outline), "{outline}");
    let (x, y, width, height) = lapce.node_bounds("Figure \"Orders");
    // Over the second of the three labels.
    move_pointer(&lapce, x + width * 0.55, y + height * 0.6);
    lapce.wait_for("the values of June", is_told);
}

pub fn a_bar_chart_tells_its_values_where_it_is_pointed_at() {
    points_at_a_chart("bar");
}

pub fn a_line_chart_tells_its_values_where_it_is_pointed_at() {
    points_at_a_chart("line");
}

pub fn tables_trees_and_sections_are_shown() {
    let cell = |text: &str| json!({"text": text});
    let (_project, mut lapce) = shown(json!([
        {
            "type": "table", "columns": [{}, {"align": "right"}, {}],
            "header": [cell("Name"), cell("Size"), cell("Note")],
            "rows": [
                [cell("`a.rs`"), cell("12"), cell("small")],
                [{"text": "All of the others together", "colSpan": 2}, cell("large")],
            ],
            "footer": [cell("Sum"), {"text": "**99**", "colSpan": 2}],
        },
        {
            "type": "tree", "root": {"name": "src", "children": [
                {"name": "main.rs", "note": "starts it"},
                {"name": "parts", "children": [{"name": "one.rs"}]},
            ]},
        },
        {
            "type": "details", "summary": "The rest", "open": false,
            "blocks": [text("Hidden at first.")],
        },
        {"type": "hologram", "size": 3},
    ]));
    let outline = lapce.snapshot();
    let at = |name: &str| {
        let cell = nodes(&outline).find(|node| {
            node.starts_with("Label") && node.contains(&format!("\"{name}\""))
        });
        let found = cell.and_then(bounds);
        found.unwrap_or_else(|| panic!("no {name}: {outline}"))
    };
    assert_eq!(count_nodes(&outline, "ColumnHeader"), 3, "{outline}");
    // A cell over two columns is followed by the third one.
    assert!((at("large").0 - at("small").0).abs() < 2.0, "{outline}");
    assert!(at("99").1 > at("large").1, "the footer is last: {outline}");
    assert!(outline.contains("starts it"), "{outline}");
    assert_eq!(count_nodes(&outline, "TreeItem \"one.rs"), 1, "{outline}");
    assert!(
        outline.contains("hologram"),
        "the unknown is named: {outline}"
    );

    assert!(!outline.contains("Hidden at first."), "{outline}");
    lapce.click_node("DisclosureTriangle \"The rest\"");
    lapce.wait_for("the section", |o| o.contains("Hidden at first."));
    lapce.click_node("DisclosureTriangle \"The rest\"");
    lapce.wait_for("it is folded", |o| !o.contains("Hidden at first."));
}

pub fn a_route_with_special_letters_is_linked_and_opened() {
    let mut project = Project::new();
    let route = "/nákup/ceník a slevy";
    project.more = vec![
        page(
            &project.fixture,
            "/start",
            "Start",
            json!([text(
                "[Prices](/n%C3%A1kup/cen%C3%ADk%20a%20slevy) and [again](</nákup/ceník a slevy#dph>)"
            )]),
        ),
        page(
            &project.fixture,
            route,
            "Ceník",
            json!([text("The prices.\n\n## DPH\n\n21 %")]),
        ),
    ];
    project.write(project.server(json!([])));
    let mut lapce = project.start();
    open_page(&mut lapce, "/start");
    for link in ["Link \"Prices\"", "Link \"again\""] {
        lapce.wait_for("the first page", |o| has_node(o, link));
        lapce.click_node(link);
        lapce.wait_for(link, |o| {
            has_node(o, "Tab \"Ceník\"") && has_node(o, "Heading \"DPH\"")
        });
        lapce.click_node("Button \"Back\"");
    }
    lapce.wait_for("the first page", |o| has_node(o, "Tab \"Start\""));
    open_page(&mut lapce, "ceník a sl");
    lapce.wait_for("it from the palette", |o| has_node(o, "Tab \"Ceník\""));
}

pub fn the_metadata_are_folded_for_people_and_a_table_for_agents() {
    let mut project = Project::new();
    let mut server = project.server(json!([text("The body.")]));
    server["frontmatter"] = json!({
        "title": "Server", "description": "What it does", "owner": "the shop team",
    });
    project.more.clear();
    project.write(server);
    let mut lapce = project.start();
    open_page(&mut lapce, "server");
    let outline = lapce.wait_for("the page", |o| o.contains("The body."));
    assert!(outline.contains("What it does"), "{outline}");
    assert!(!outline.contains("the shop team"), "{outline}");
    lapce.click_node("DisclosureTriangle \"Metadata\"");
    lapce.wait_for("the metadata", |o| o.contains("the shop team"));

    lapce.click_node("Button \"Agents\"");
    let outline = lapce.wait_for("the page for agents", |o| {
        !has_node(o, "DisclosureTriangle \"Metadata\"") && o.contains("The body.")
    });
    let top = |what: &str| {
        let node = nodes(&outline).find(|node| node.contains(what));
        node.and_then(bounds).unwrap().1
    };
    assert!(top("the shop team") < top("The body."), "{outline}");
}

pub fn a_tab_keeps_for_whom_it_shows_pages() {
    let project = Project::new();
    let mut lapce = project.start();
    open_page(&mut lapce, "server");
    lapce.wait_for("the page", |o| has_node(o, "Link \"storage\""));
    lapce.click_node("Button \"Agents\"");
    lapce.wait_for("it for agents", |o| {
        let button = find_node(o, "Button \"Agents\"");
        button.is_some_and(|button| button.contains(" checked"))
    });
    lapce.wait_for("the link", |o| has_node(o, "Link \"storage\""));
    lapce.click_node("Link \"storage\"");
    lapce.wait_for("the next page for agents too", |o| {
        o.contains("Read the schema.") && !o.contains("Data are in SQLite.")
    });
    lapce.click_node("Button \"Humans\"");
    lapce.wait_for("it for people", |o| o.contains("Data are in SQLite."));
}

pub fn a_page_that_is_removed_says_so_and_comes_back() {
    let (mut project, mut lapce) = shown(json!([text("Still here.")]));
    let page = project.more.pop().unwrap();
    project.write(project.server(json!([])));
    lapce.wait_for("that it is gone", |o| {
        o.contains("There is no page /blocks") && has_node(o, "Button \"Try Again\"")
    });
    project.more.push(page);
    project.write(project.server(json!([])));
    lapce.wait_for("it is back", |o| {
        o.contains("Still here.") && !o.contains("There is no page")
    });
}

pub fn a_change_above_what_is_read_moves_nothing() {
    let project = Project::new();
    let mut lapce = project.start();
    open_page(&mut lapce, "server");
    lapce.wait_for("the page", |o| has_node(o, "Link \"ports\""));
    let (x, y, width, height) = lapce.node_bounds("Group \"Server\"");
    turn_wheel(&lapce, x + width / 2.0, y + height / 2.0, 0.0, -15.0);
    lapce.settle();
    let place = |outline: &str| {
        nodes(outline)
            .filter(|node| node.starts_with("Label value=\"First line "))
            .filter_map(|node| Some((node.split('"').nth(1)?, bounds(node)?.1)))
            .find(|(_, top)| *top > y + 60.0)
            .map(|(name, top)| (name.to_string(), top))
            .unwrap_or_else(|| panic!("a line: {outline}"))
    };
    let before = place(&lapce.snapshot());
    let mut blocks = server_blocks("The port is 8080.");
    let longer = "One more paragraph.\n\n".repeat(5);
    blocks[0] = text(&format!("{longer}See [storage](/server/storage)."));
    project.write(project.server(blocks));
    let asked = project.log.clone();
    lapce.wait_until("the page is asked for again", move || {
        let log = std::fs::read_to_string(&asked).unwrap();
        log.matches("\"method\":\"docs/render\"").count() == 2
    });
    lapce.settle();
    let (name, top) = place(&lapce.snapshot());
    assert_eq!(name, before.0);
    assert!((top - before.1).abs() <= 1.0, "{top} {before:?}");
}

pub fn one_of_hundreds_of_pages_is_found_and_opened_from_the_panel() {
    let mut project = Project::new();
    project.more = (0..600)
        .map(|n| {
            page(
                &project.fixture,
                &format!("/many/page-{n}"),
                &format!("Page number {n}"),
                json!([text("One of many.")]),
            )
        })
        .collect();
    project.write(project.server(json!([])));
    let mut lapce = project.start();
    open_page(&mut lapce, "number 457");
    lapce.wait_for("it", |o| has_node(o, "Tab \"Page number 457\""));

    lapce.click_panel_switcher("Pages");
    let outline =
        lapce.wait_for("the tree", |o| has_node(o, "TreeItem \"Page number 0\""));
    let rows = count_nodes(&outline, "TreeItem ");
    assert!(rows < 100, "only those near what shows are built: {rows}");
    let (x, y, _, _) = lapce.node_bounds("TreeItem \"Page number 0\"");
    let last = "TreeItem \"Page number 599\"";
    for _ in 0..60 {
        if has_node(&lapce.snapshot(), last) {
            break;
        }
        turn_wheel(&lapce, x + 60.0, y + 5.0, 0.0, -400.0);
        lapce.settle();
    }
    lapce.scroll_into_view(last);
    lapce.click_node(last);
    lapce.wait_for("the last one", |o| has_node(o, "Tab \"Page number 599\""));
}

pub fn an_action_that_works_says_nothing_and_can_be_used_again() {
    let mut project = Project::new();
    project.answers = json!({
        "docs/build": {"result": {"written": 3, "problems": []}},
    });
    project.write(project.server(json!([])));
    let mut lapce = project.start();
    open_page(&mut lapce, "storage");
    lapce.wait_for("the page", |o| has_node(o, "Button \"Rebuild\""));
    for times in 1..=2 {
        lapce.click_node("Button \"Rebuild\"");
        lapce.wait_for("the question", |o| {
            has_node(o, "AlertDialog \"Rebuild all pages?\"")
        });
        // Without the pointer.
        lapce.press_key("Tab", &[]);
        lapce.press_key("Enter", &[]);
        lapce.wait_for("the button is free", |o| {
            !has_node(o, "AlertDialog") && !o.contains("Rebuild\u{2026}")
        });
        assert_eq!(project.requests("docs/build"), times);
    }
    lapce.click_node("Button \"Rebuild\"");
    lapce.wait_for("the question", |o| has_node(o, "AlertDialog"));
    lapce.press_key("Escape", &[]);
    lapce.wait_for("no question", |o| {
        !has_node(o, "AlertDialog") && !o.contains("Rebuild\u{2026}")
    });
    assert_eq!(project.requests("docs/build"), 2);
}
