//! The columns of the window: the left panels, the agent, the centre and the right panels.

use agent_ui::ConnectionState;
use floem::reactive::{SignalGet, SignalUpdate};
use lapce::{
    panel::{columns::AgentPlace, kind::PanelKind, position::PanelPosition},
    window_tab::Focus,
};
use serde_json::{Value, json};

use crate::{
    agent::{connection, fixture, prompt},
    driver::{AGENT_WIDTH, Fixture, Lapce, WINDOW, bounds, find_node, has_node},
    tests::{
        drag, open_confirmed, read_first_tab, resized_window_layout, show_messages,
        with_first_tab,
    },
};

const COLUMN: &str = "Group \"Agent\"";
const TOGGLE: &str = "Button \"Toggle Agent\"";
const TERMINAL: &str = "Terminal \"Terminal\"";
/// The width of the left panels by default.
const LEFT: f64 = 250.0;
/// The least widths of the agent's column, of the centre and of the panels beside them.
const AGENT_LEAST: f64 = 280.0;
const CENTRE_LEAST: f64 = 300.0;
const SIDE_LEAST: f64 = 150.0;

fn started() -> Lapce {
    let mut lapce = Lapce::start(fixture());
    lapce.settle();
    lapce
}

/// Where the agent's column is and how wide.
fn column(lapce: &mut Lapce) -> Option<(f64, f64)> {
    let outline = lapce.snapshot();
    // The box in the column is without the border on its right.
    find_node(&outline, COLUMN)
        .and_then(bounds)
        .map(|(x, _, width, _)| (x, width + 1.0))
}

fn place(lapce: &Lapce) -> AgentPlace {
    read_first_tab(lapce, |tab| tab.panel.columns.get_untracked().agent)
}

/// The width of the centre as it was laid out last.
fn centre(lapce: &Lapce) -> f64 {
    read_first_tab(lapce, |tab| tab.main_split.width.get_untracked())
}

fn focus(lapce: &Lapce) -> Focus {
    read_first_tab(lapce, |tab| tab.common.focus.get_untracked())
}

/// Drags the column's right edge from `from` to `to`.
fn drag_edge(lapce: &mut Lapce, from: f64, to: f64) {
    // The last step of a drag goes a pixel further.
    drag(
        lapce,
        (from - 1.0, 200.0, 0.0, 0.0),
        (to - 2.0, 200.0, 0.0, 0.0),
        0.0,
    );
}

pub fn the_window_starts_with_the_files_the_agent_and_the_editors_over_a_terminal() {
    let mut lapce = started();
    open_confirmed(&mut lapce, "notes.txt");
    let outline = lapce.snapshot();
    let at = |node: &str| {
        find_node(&outline, node)
            .and_then(bounds)
            .unwrap_or_else(|| panic!("no {node}:\n{outline}"))
    };
    let (files, _, _, _) = at("Label value=\"File Explorer\"");
    assert!(files < LEFT, "{outline}");
    let (x, y, width, height) = at(COLUMN);
    assert_eq!((x, width), (LEFT, AGENT_WIDTH - 1.0), "{outline}");

    let (tab_x, _, _, _) = at("Tab \"notes.txt\"");
    let (terminal_x, terminal_y, _, terminal_height) = at(TERMINAL);
    assert!(tab_x >= LEFT + AGENT_WIDTH, "{outline}");
    assert!(terminal_x >= LEFT + AGENT_WIDTH, "{outline}");
    assert!(
        y < terminal_y && y + height >= terminal_y + terminal_height,
        "the column is beside the terminal too:\n{outline}"
    );
    assert_eq!(centre(&lapce), WINDOW.0 - LEFT - AGENT_WIDTH);
    for hidden in ["Button \"Search\"", "Button \"Problems\""] {
        assert!(!has_node(&outline, hidden), "{hidden}:\n{outline}");
    }

    // The other panels are all on the right.
    lapce.click_node("Button \"Toggle Right Panel\"");
    lapce.settle();
    let outline = lapce.snapshot();
    for shown in ["Search", "Problems", "Plugins", "Debug", "Document Symbol"] {
        let (x, _, width, _) = find_node(&outline, &format!("Button {shown:?}"))
            .and_then(bounds)
            .unwrap_or_else(|| panic!("no {shown}:\n{outline}"));
        assert!(x > 900.0 && x + width <= WINDOW.0, "{shown}:\n{outline}");
    }
}

pub fn messages_leave_the_buttons_of_the_right_panels_free() {
    let mut lapce = started();
    lapce.toggle_right_panels();
    show_messages(&mut lapce, &["one"]);
    let outline = lapce.snapshot();
    let at = |node: &str| {
        find_node(&outline, node)
            .and_then(bounds)
            .unwrap_or_else(|| panic!("no {node}:\n{outline}"))
    };
    let (close, _, width, _) = at("Button \"Close\"");
    let (panel, _, _, _) = at("Button \"Document Symbol\"");
    assert!(close + width <= panel, "{outline}");

    // They go back to the window's edge with the panels.
    lapce.toggle_right_panels();
    let outline = lapce.snapshot();
    let (x, _, _, _) = find_node(&outline, "Label value=\"Said\"")
        .and_then(bounds)
        .unwrap_or_else(|| panic!("no message:\n{outline}"));
    assert!(x > WINDOW.0 - 360.0, "{outline}");
}

pub fn the_agents_column_is_resized_by_its_edge_between_its_bounds() {
    let mut lapce = started();
    let edge = LEFT + AGENT_WIDTH;
    drag_edge(&mut lapce, edge, edge + 100.0);
    let (x, width) = column(&mut lapce).unwrap();
    assert_eq!(x, LEFT);
    assert!((width - AGENT_WIDTH - 100.0).abs() <= 1.0, "{width}");

    drag_edge(&mut lapce, LEFT + width, LEFT + 20.0);
    assert_eq!(column(&mut lapce), Some((LEFT, AGENT_LEAST)));

    drag_edge(&mut lapce, LEFT + AGENT_LEAST, WINDOW.0 - 20.0);
    let widest = WINDOW.0 - LEFT - CENTRE_LEAST;
    assert_eq!(column(&mut lapce), Some((LEFT, widest)));
    assert_eq!(centre(&lapce), CENTRE_LEAST);
    assert_eq!(connection(&lapce), ConnectionState::Idle);
}

pub fn the_agents_column_is_toggled_by_its_button_and_commands() {
    let mut lapce = started();
    open_confirmed(&mut lapce, "notes.txt");
    for how in [TOGGLE, "Toggle Agent Visual"] {
        for shown in [false, true] {
            if how == TOGGLE {
                lapce.click_node(TOGGLE);
                lapce.settle();
            } else {
                lapce.run_command(how);
            }
            assert_eq!(column(&mut lapce).is_some(), shown, "{how}");
            assert_eq!(focus(&lapce), Focus::Workbench, "{how}");
            let agent = if shown { AGENT_WIDTH } else { 0.0 };
            assert_eq!(centre(&lapce), WINDOW.0 - LEFT - agent, "{how}");
        }
    }
    assert_eq!(
        connection(&lapce),
        ConnectionState::Idle,
        "showing the column starts no agent"
    );

    lapce.click_node(TOGGLE);
    lapce.settle();
    lapce.run_command("Toggle Agent Focus");
    assert_eq!(focus(&lapce), Focus::Agent);
    assert!(column(&mut lapce).is_some());
    lapce.wait_for("the agent is ready", |o| {
        has_node(o, "Label value=\"Ready\"")
    });
    // The focus does not stay in a hidden message.
    lapce.click_node(TOGGLE);
    lapce.settle();
    assert_eq!(column(&mut lapce), None);
    assert_eq!(focus(&lapce), Focus::Workbench);
}

pub fn only_the_focus_of_the_message_starts_the_agent() {
    let mut lapce = started();
    open_confirmed(&mut lapce, "notes.txt");
    lapce.focus_terminal();
    lapce.run_command("Toggle Agent Visual");
    lapce.run_command("Toggle Agent Visual");
    lapce.focus_editor();
    assert_eq!(connection(&lapce), ConnectionState::Idle);
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "Label value=\"Not started\""),
        "{outline}"
    );

    let (x, y, width, height) =
        lapce.node_bounds("Label value=\"Message the agent\"");
    lapce.click_at(x + width / 2.0, y + height / 2.0);
    assert_eq!(focus(&lapce), Focus::Agent);
    lapce.wait_for("the agent is ready", |o| {
        has_node(o, "Label value=\"Ready\"")
    });
    prompt(&mut lapce, "hello");
    lapce.wait_for("the answer", |o| o.contains("You said: hello"));
}

pub fn a_maximized_agent_covers_the_centre_until_the_centre_is_used() {
    let mut lapce = started();
    open_confirmed(&mut lapce, "notes.txt");
    let maximize = |lapce: &mut Lapce| {
        lapce.run_command("Toggle Agent Maximized");
        assert_eq!(place(lapce), AgentPlace::Centre);
        assert_eq!(focus(lapce), Focus::Agent);
        let outline = lapce.snapshot();
        let (x, _, width, _) = find_node(&outline, COLUMN).and_then(bounds).unwrap();
        assert_eq!((x, width), (LEFT, WINDOW.0 - LEFT), "{outline}");
        for covered in ["Tab \"notes.txt\"", TERMINAL] {
            assert!(!has_node(&outline, covered), "{covered}:\n{outline}");
        }
    };
    let uncovered = |lapce: &mut Lapce, how: &str| {
        lapce.settle();
        assert_eq!(place(lapce), AgentPlace::Column(AGENT_WIDTH), "{how}");
        let outline = lapce.snapshot();
        for node in ["Tab \"notes.txt\"", TERMINAL] {
            assert!(has_node(&outline, node), "{how}: {node}:\n{outline}");
        }
    };

    maximize(&mut lapce);
    lapce.run_command("Toggle Agent Maximized");
    uncovered(&mut lapce, "the command");

    maximize(&mut lapce);
    lapce.click_node("Label value=\"notes.txt\"");
    uncovered(&mut lapce, "a file opened from the explorer");

    maximize(&mut lapce);
    lapce.run_command("Open Settings");
    uncovered(&mut lapce, "the settings opened");

    maximize(&mut lapce);
    lapce.run_command("Toggle Terminal Focus");
    uncovered(&mut lapce, "the terminal focused");

    maximize(&mut lapce);
    lapce.click_node(TOGGLE);
    lapce.settle();
    assert_eq!(place(&lapce), AgentPlace::Hidden);
    lapce.click_node(TOGGLE);
    uncovered(&mut lapce, "hidden and shown again");

    // The editor is as it was.
    lapce.click_node("Tab \"notes.txt\"");
    lapce.focus_editor();
    lapce.type_text("and after ");
    lapce.settle();
    let text = lapce.document_text("notes.txt").unwrap();
    assert!(text.contains("and after"), "{text}");
}

pub fn a_popup_over_a_maximized_agent_leaves_it_maximized() {
    let mut lapce = started();
    open_confirmed(&mut lapce, "notes.txt");
    lapce.run_command("Toggle Agent Maximized");

    lapce.press_command_key("p", &["shift"]);
    lapce.settle();
    assert_eq!(focus(&lapce), Focus::Palette);
    lapce.press_key("Escape", &[]);
    lapce.settle();
    assert_eq!(focus(&lapce), Focus::Agent);
    assert_eq!(place(&lapce), AgentPlace::Centre);

    // So does hiding the left panels, by a command from the palette.
    lapce.run_command("Toggle Left Panel");
    assert_eq!(focus(&lapce), Focus::Agent);
    assert_eq!(place(&lapce), AgentPlace::Centre);
    lapce.type_text("to the agent");
    lapce.settle();
    let text = lapce.document_text("notes.txt").unwrap();
    assert!(!text.contains("to the agent"), "{text}");
}

/// Closes the window, does `between` and starts Lapce on the same profile.
fn restarted(mut lapce: Lapce, between: impl FnOnce(&Fixture)) -> Lapce {
    let fixture = lapce.fixture.clone();
    lapce.close_the_last_window_by_request();
    drop(lapce);
    between(&fixture);
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    lapce
}

pub fn the_agents_column_is_there_again_after_a_restart() {
    let mut lapce = started();
    let edge = LEFT + AGENT_WIDTH;
    drag_edge(&mut lapce, edge, edge - 120.0);
    let resized = column(&mut lapce).unwrap();
    assert!(resized.1 < AGENT_WIDTH - 100.0, "{resized:?}");

    let mut lapce = restarted(lapce, |_| {});
    assert_eq!(column(&mut lapce), Some(resized));
    assert_eq!(
        connection(&lapce),
        ConnectionState::Idle,
        "a restored column starts no agent"
    );

    lapce.click_node(TOGGLE);
    lapce.settle();
    let mut lapce = restarted(lapce, |_| {});
    assert_eq!(column(&mut lapce), None);
    lapce.click_node(TOGGLE);
    lapce.settle();
    assert_eq!(column(&mut lapce), Some(resized), "the width is kept too");
}

/// Turns what is stored in the profile into what a version before the agent's column stored.
fn store_the_old_layout(fixture: &Fixture) {
    let db = fixture.profile().join("config/db");
    let order = json!({
        "LeftTop": ["Search", "FileExplorer", "Plugin", "SourceControl", "Debug"],
        "BottomLeft": ["Terminal", "Problem", "CallHierarchy", "References"],
        "RightTop": ["DocumentSymbol", "Implementation", "Agent"],
    });
    std::fs::write(db.join("panel_orders"), order.to_string()).unwrap();
    let mut changed = 0;
    for folder in std::fs::read_dir(db.join("workspaces")).unwrap() {
        let path = folder.unwrap().path().join("workspace_info");
        let Ok(info) = std::fs::read_to_string(&path) else {
            continue;
        };
        let mut info: Value = serde_json::from_str(&info).unwrap();
        let shown = json!({ "active": 2, "shown": true, "maximized": false });
        let hidden = json!({ "active": 0, "shown": false, "maximized": false });
        let sections = info["panel"]["sections"].clone();
        info["panel"] = json!({
            "panels": order,
            "styles": {
                "LeftTop": hidden, "LeftBottom": hidden,
                "BottomLeft": hidden, "BottomRight": hidden,
                "RightTop": shown, "RightBottom": hidden,
            },
            "size": {
                "left": 170.0, "left_split": 0.5,
                "bottom": 170.0, "bottom_split": 0.5,
                "right": 170.0, "right_split": 0.5,
            },
            "sections": sections,
        });
        std::fs::write(&path, info.to_string()).unwrap();
        changed += 1;
    }
    assert_eq!(changed, 1, "one workspace is stored");
}

pub fn a_layout_of_an_older_version_is_replaced_once() {
    let mut lapce = started();
    open_confirmed(&mut lapce, "notes.txt");
    let mut lapce = restarted(lapce, store_the_old_layout);
    assert_eq!(column(&mut lapce), Some((LEFT, AGENT_WIDTH)));
    let outline = lapce.snapshot();
    assert!(
        has_node(&outline, "Tab \"notes.txt\""),
        "the open files stay:\n{outline}"
    );
    assert!(has_node(&outline, TERMINAL), "{outline}");
    let search = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            tab.panel.panel_position(&PanelKind::Search).unwrap().1
        })
    };
    assert_eq!(search(&lapce), PanelPosition::RightTop);

    // What the user changes after that is kept.
    lapce.click_node(TOGGLE);
    lapce.click_node("Button \"Toggle Right Panel\"");
    lapce.settle();
    let from = lapce.node_bounds("Button \"Search\"");
    drag(&mut lapce, from, (100.0, 480.0, 0.0, 0.0), 0.0);
    assert_eq!(search(&lapce), PanelPosition::LeftBottom);
    let mut lapce = restarted(lapce, |_| {});
    assert_eq!(column(&mut lapce), None);
    assert_eq!(search(&lapce), PanelPosition::LeftBottom);
}

pub fn the_agent_gives_way_in_a_narrow_window() {
    let mut lapce = started();
    open_confirmed(&mut lapce, "notes.txt");
    resized_window_layout(&mut lapce, 800, 600);
    let agent = 800.0 - CENTRE_LEAST - LEFT;
    assert!(agent < AGENT_LEAST, "the left panels have to shrink too");
    assert_eq!(
        column(&mut lapce),
        Some((800.0 - CENTRE_LEAST - AGENT_LEAST, AGENT_LEAST))
    );
    assert_eq!(centre(&lapce), CENTRE_LEAST);

    resized_window_layout(&mut lapce, 700, 600);
    assert_eq!(column(&mut lapce), None);
    assert_eq!(centre(&lapce), 700.0 - LEFT);
    assert_eq!(connection(&lapce), ConnectionState::Idle);

    // Asked for, it is in the place of the centre while it has the focus.
    lapce.click_node(TOGGLE);
    lapce.settle();
    assert_eq!(place(&lapce), AgentPlace::Centre);
    assert_eq!(focus(&lapce), Focus::Agent);
    lapce.click_node("Label value=\"notes.txt\"");
    lapce.settle();
    assert_eq!(place(&lapce), AgentPlace::Hidden);
    let outline = lapce.snapshot();
    assert!(has_node(&outline, "Tab \"notes.txt\""), "{outline}");

    // The width the user set comes back with the space.
    resized_window_layout(&mut lapce, 1280, 600);
    assert_eq!(column(&mut lapce), Some((LEFT, AGENT_WIDTH)));
}

pub fn the_side_panels_leave_the_centre_its_least_width() {
    let mut lapce = started();
    lapce.click_node("Button \"Toggle Right Panel\"");
    lapce.settle();
    assert_eq!(centre(&lapce), CENTRE_LEAST);
    drag(
        &mut lapce,
        (LEFT - 1.0, 200.0, 0.0, 0.0),
        (WINDOW.0 - 50.0, 200.0, 0.0, 0.0),
        0.0,
    );
    let columns = read_first_tab(&lapce, |tab| tab.panel.columns.get_untracked());
    assert_eq!(columns.right, Some(SIDE_LEAST));
    assert_eq!(columns.agent, AgentPlace::Column(AGENT_LEAST));
    assert_eq!(
        columns.left,
        Some(WINDOW.0 - CENTRE_LEAST - AGENT_LEAST - SIDE_LEAST)
    );
    assert_eq!(centre(&lapce), CENTRE_LEAST);

    // The sides are as the user left them when the agent's column goes.
    with_first_tab(&mut lapce, |tab| {
        tab.panel.agent.update(|agent| agent.shown = false);
    });
    lapce.settle();
    assert_eq!(centre(&lapce), CENTRE_LEAST + AGENT_LEAST);
}
