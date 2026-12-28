//! The Projects section when something is not as usual: a folder that is gone, several threads at
//! once, two windows, long names; and its keys and menus.

use bridge::fake_bridge::script::Stored;

use crate::{
    agent::{prompt, says},
    driver::{Lapce, bounds, find_node, has_node, node_id},
    projects::{folder, running, started, workspace_name},
    threads::{asked, fixture, stored},
};

fn is_ready(outline: &str) -> bool {
    has_node(outline, "Label value=\"Ready\"")
}

/// Shows the thread of the project `one`, in its own window tab.
fn open_one(lapce: &mut Lapce) {
    lapce.click_node("TreeItem \"a thread of one (idle)\"");
    lapce.wait_for("the thread of one", |o| {
        says(o, "User message", "a thread of one") && is_ready(o)
    });
}

pub fn a_folder_that_is_not_there_is_looked_for_again() {
    let mut lapce = started();
    let gone = "TreeItem \"gone (missing)\"";
    lapce.wait_for("what is missing", |o| has_node(o, gone));
    lapce.click_node(gone);
    lapce.wait_for("that it is not there", |o| {
        o.contains("/gone is not there.")
    });
    assert_eq!(running(&lapce).1, 1);

    let (one, back) = (
        folder(&lapce.fixture, "one"),
        folder(&lapce.fixture, "gone"),
    );
    std::fs::create_dir(&back).unwrap();
    std::fs::write(back.join("in-gone.txt"), "text\n").unwrap();
    std::fs::rename(&one, one.with_file_name("moved")).unwrap();
    lapce.run_command("Projects: Refresh");
    lapce.wait_for("what is there now", |o| {
        has_node(o, "TreeItem \"gone (idle)\"")
            && has_node(o, "TreeItem \"one (missing)\"")
    });
    lapce.click_node("TreeItem \"gone (idle)\"");
    lapce.wait_for("its files", |o| has_node(o, "Label value=\"in-gone.txt\""));
    assert_eq!(running(&lapce).1, 2);
}

pub fn a_project_has_the_state_of_the_thread_that_needs_the_user_most() {
    let mut lapce = started();
    open_one(&mut lapce);
    let here = workspace_name(&lapce);
    let is = |outline: &str, state: &str| {
        has_node(outline, &format!("TreeItem \"one ({state})\""))
            && has_node(outline, &format!("Tab \"one ({state})\""))
    };
    // Each needs the user more than those before it.
    for (what, state) in [
        ("+hold", "working"),
        ("+permission", "waiting"),
        ("+fail", "failed"),
    ] {
        prompt(&mut lapce, what);
        lapce.wait_for(state, |o| is(o, state));
        lapce.run_command("Agent: New Thread");
        lapce.wait_for("another thread", is_ready);
    }
    // It is seen from another project too, also when it is folded.
    lapce.click_node(&format!("TreeItem \"{here} (idle)\""));
    lapce.wait_for("the first project", |o| {
        has_node(o, "Label value=\"notes.txt\"") && is(o, "failed")
    });
    lapce.run_command("Projects: Focus");
    lapce.press_key("Home", &[]);
    lapce.press_key("ArrowDown", &[]);
    lapce.press_key("ArrowDown", &[]);
    lapce.press_key("ArrowLeft", &[]);
    lapce.wait_for("it is folded", |o| {
        !has_node(o, "TreeItem \"+fail") && is(o, "failed")
    });
}

pub fn closing_a_tab_asks_when_an_agent_works_and_keeps_the_project() {
    let mut lapce = started();
    open_one(&mut lapce);
    prompt(&mut lapce, "+hold");
    lapce.wait_for("it works", |o| has_node(o, "Tab \"one (working)\""));
    lapce.run_command("Close Current Window Tab");
    lapce.wait_for("the question", |o| o.contains("An agent still works"));
    lapce.click_node("Label value=\"Cancel\"");
    lapce.settle();
    assert!(has_node(&lapce.snapshot(), "Tab \"one (working)\""));
    assert_eq!(running(&lapce).1, 2);

    lapce.run_command("Agent: Stop");
    lapce.wait_for("it is stopped", is_ready);
    lapce.run_command("Close Current Window Tab");
    lapce.wait_for("the tab is gone, not the project", |o| {
        !has_node(o, "Tab \"one ") && has_node(o, "TreeItem \"one (idle)\"")
    });
    assert_eq!(running(&lapce).1, 1);
    // Its thread can be opened again.
    open_one(&mut lapce);
    assert_eq!(running(&lapce).1, 2);
}

pub fn a_project_runs_in_one_window_only() {
    let mut lapce = started();
    let first = lapce.windows();
    lapce.run_command("New Window");
    let both = lapce.wait_for_windows(2);
    let new = both.iter().copied().find(|w| !first.contains(w)).unwrap();
    lapce.switch_to_window(new);
    let here = workspace_name(&lapce);
    let row = format!("TreeItem \"{here} (idle)\"");
    lapce.wait_for("the projects in the new window", |o| has_node(o, &row));
    assert_eq!(running(&lapce).1, 2);
    // The window has no size in the headless app, so the pointer reaches nothing in it.
    let outline = lapce.snapshot();
    let row = find_node(&outline, "TreeItem \"a thread here (idle)\"");
    lapce.click(row.and_then(node_id).unwrap());
    lapce.settle();
    assert_eq!(running(&lapce).1, 2, "no other tab is made for it");
    let outline = lapce.snapshot();
    assert!(
        !has_node(&outline, "Label value=\"notes.txt\""),
        "{outline}"
    );
    lapce.switch_to_window(first[0]);
    lapce.wait_for("the thread where the project runs", |o| {
        says(o, "User message", "a thread here") && is_ready(o)
    });
}

pub fn long_names_leave_the_buttons_in_the_panel() {
    let name = "a-project-with-a-name-that-is-much-longer-than-the-panel-is-wide";
    let title = "a thread whose title is much longer than the panel is wide, too";
    let base = fixture(|fixture| {
        Stored::default().thread(&folder(fixture, name), "long", title)
    });
    let path = folder(&base, name);
    std::fs::create_dir_all(&path).unwrap();
    let info = serde_json::json!({"projects": [
        {"path": base.workspace()}, {"path": path},
    ]});
    let store = base.profile().join("config/db/projects");
    std::fs::write(store, info.to_string()).unwrap();
    let mut lapce = Lapce::start(base);
    let button = format!("Button \"New Thread in {name}\"");
    let row = format!("TreeItem \"{title} (idle)\"");
    let outline =
        lapce.wait_for("both rows", |o| has_node(o, &button) && has_node(o, &row));
    for node in [&button, &row] {
        let (x, _, width, _) = find_node(&outline, node).and_then(bounds).unwrap();
        assert!(x + width <= 250.0, "{node}: {outline}");
    }
    lapce.click_node(&button);
    lapce.wait_for("a new thread there", |o| {
        is_ready(o) && has_node(o, &format!("Tab \"{name} (idle)\""))
    });
    let new = asked(&lapce, "new").pop().unwrap();
    assert!(new["cwd"].as_str().unwrap().ends_with(name), "{new}");
}

pub fn the_filter_finds_projects_and_folded_threads() {
    let mut lapce = started();
    lapce.run_command("Projects: Focus");
    lapce.press_key("Home", &[]);
    lapce.press_key("ArrowDown", &[]);
    lapce.press_key("ArrowDown", &[]);
    lapce.press_key("ArrowLeft", &[]);
    let of_one = "TreeItem \"a thread of one (idle)\"";
    lapce.wait_for("one is folded", |o| !has_node(o, of_one));
    lapce.press_key("ArrowRight", &[]);
    lapce.wait_for("one is unfolded", |o| has_node(o, of_one));
    lapce.press_key("ArrowLeft", &[]);
    lapce.wait_for("one is folded again", |o| !has_node(o, of_one));

    lapce.click_node("TextInput \"Filter threads\"");
    lapce.type_text("two");
    // All of a project with the name.
    lapce.wait_for("the project", |o| {
        has_node(o, "TreeItem \"a thread of two (idle)\"")
            && !has_node(o, "TreeItem \"one ")
    });
    lapce.press_key("Escape", &[]);
    lapce.type_text("of one");
    lapce.wait_for("the thread in the folded project", |o| {
        has_node(o, of_one) && !has_node(o, "TreeItem \"a thread of two")
    });
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the thread", |o| {
        says(o, "User message", "a thread of one") && is_ready(o)
    });
}

pub fn a_thread_started_elsewhere_is_listed_by_refresh() {
    let mut lapce = started();
    let row = "TreeItem \"from a terminal (idle)\"";
    let file = lapce.fixture.profile().join("threads.json");
    let here = lapce.fixture.workspace().to_path_buf();
    stored(&lapce)
        .thread(&here, "terminal", "from a terminal")
        .write(&file);
    lapce.settle();
    assert!(!has_node(&lapce.snapshot(), row));
    lapce.click_node("Button \"Refresh Projects\"");
    lapce.wait_for("the new thread", |o| has_node(o, row));
}

/// The list is used without a pointer from the palette to the open thread.
pub fn a_thread_is_opened_and_started_with_keys() {
    let mut lapce = started();
    lapce.run_command("Projects: Focus");
    lapce.press_key("End", &[]);
    lapce.press_key("Home", &[]);
    lapce.press_key("ArrowDown", &[]);
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the thread", |o| {
        says(o, "User message", "a thread here") && is_ready(o)
    });
    // The message has the focus then.
    prompt(&mut lapce, "from the keys");
    lapce.wait_for("the answer", |o| {
        says(o, "Agent message", "You said: from the keys")
    });
}

/// Gives the window the focus of the system or takes it.
fn focus_window(lapce: &mut Lapce, has_focus: bool) {
    lapce.with_headless(move |lapce| {
        let window = lapce.app.windows()[0];
        let event = winit::event::WindowEvent::Focused(has_focus);
        lapce.app.send_window_event(window, event);
    });
    lapce.settle();
}

pub fn an_agent_that_ends_while_the_window_has_no_focus_is_unread() {
    let mut lapce = started();
    lapce.click_node("TreeItem \"a thread here (idle)\"");
    lapce.wait_for("the thread", |o| {
        says(o, "User message", "a thread here") && is_ready(o)
    });
    prompt(&mut lapce, "+until:go.txt");
    lapce.wait_for("it works", |o| {
        has_node(o, "TreeItem \"a thread here (working)\"")
    });
    focus_window(&mut lapce, false);
    std::fs::write(lapce.fixture.workspace().join("go.txt"), "").unwrap();
    // It is shown, but nobody looks.
    lapce.wait_for("it is unread", |o| {
        has_node(o, "TreeItem \"a thread here (unread)\"")
    });
    focus_window(&mut lapce, true);
    lapce.wait_for("it is read", |o| {
        has_node(o, "TreeItem \"a thread here (idle)\"")
    });
}
