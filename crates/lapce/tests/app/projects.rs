//! The Projects section over the file explorer: the projects and the threads in them, over the
//! fake bridge.

use std::path::{Path, PathBuf};

use bridge::fake_bridge::script::Stored;
use serde_json::{Value, json};

use crate::{
    agent::{prompt, says},
    driver::{Fixture, Lapce, bounds, find_node, has_node, logged, nodes},
    layout::restarted,
    tests::{drag, two_files},
    threads,
};

/// The folder of another project of the fixture.
pub fn folder(fixture: &Fixture, name: &str) -> PathBuf {
    fixture.profile().join("projects").join(name)
}

fn store(fixture: &Fixture) -> PathBuf {
    fixture.profile().join("config/db/projects")
}

/// Stores the projects as a session before did: the workspace, `one`, `two` and `gone`, whose
/// folder is not there.
pub fn with_projects(fixture: Fixture) -> Fixture {
    let mut projects = vec![json!({ "path": fixture.workspace() })];
    for name in ["one", "two", "gone"] {
        let path = folder(&fixture, name);
        projects.push(json!({ "path": path }));
        if name != "gone" {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join(format!("in-{name}.txt")), "text\n").unwrap();
        }
    }
    let info = json!({ "projects": projects });
    std::fs::write(store(&fixture), info.to_string()).unwrap();
    fixture
}

fn stored_projects(fixture: &Fixture) -> Value {
    let text = std::fs::read_to_string(store(fixture)).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The app with those projects and a thread in each but the last.
pub fn started() -> Lapce {
    let fixture = threads::fixture(|fixture| {
        Stored::default()
            .thread(fixture.workspace(), "here", "a thread here")
            .thread(&folder(fixture, "one"), "first", "a thread of one")
            .thread(&folder(fixture, "two"), "second", "a thread of two")
    });
    let mut lapce = Lapce::start(with_projects(fixture));
    lapce.wait_for("the threads of all projects", |o| {
        has_node(o, "TreeItem \"a thread here (idle)\"")
            && has_node(o, "TreeItem \"a thread of one (idle)\"")
            && has_node(o, "TreeItem \"a thread of two (idle)\"")
    });
    lapce
}

/// How many bridges and how many window tabs, each with a proxy, there are.
pub fn running(lapce: &Lapce) -> (usize, usize) {
    let bridges = logged(lapce.fixture.profile())
        .matches("bridge: started")
        .count();
    let tabs = lapce.with_app(|app| {
        use floem::reactive::{SignalGet, SignalWith};
        let windows = app.windows.get_untracked();
        windows
            .values()
            .map(|window| window.window_tabs.with_untracked(|tabs| tabs.len()))
            .sum()
    });
    (bridges, tabs)
}

/// The names of the rows from the top, without what is in the parentheses.
pub fn listed(lapce: &mut Lapce) -> Vec<String> {
    let outline = lapce.snapshot();
    let rows = nodes(&outline).filter_map(|node| {
        let name = node.strip_prefix("TreeItem \"")?.split('"').next()?;
        Some(name.split_once(" (")?.0.to_string())
    });
    rows.collect()
}

pub fn workspace_name(lapce: &Lapce) -> String {
    let name = lapce.fixture.workspace().file_name().unwrap();
    name.to_string_lossy().into_owned()
}

pub fn the_threads_of_projects_that_do_not_run_are_listed() {
    let mut lapce = started();
    lapce.wait_for("the project that is not there", |o| {
        has_node(o, "TreeItem \"gone (missing)\"")
            && has_node(o, "Label value=\"The folder is not there.\"")
    });
    assert_eq!(running(&lapce), (1, 1), "one bridge lists them all");
    let starts = |lapce: &Lapce| {
        let threads = threads::stored(lapce).threads;
        threads.iter().map(|thread| thread.starts).sum::<u32>()
    };
    assert_eq!(starts(&lapce), 0, "no agent was started");
}

pub fn a_thread_of_another_project_is_opened_in_its_own_tab() {
    let mut lapce = started();
    lapce.click_node("TreeItem \"a thread of one (idle)\"");
    lapce.wait_for("the thread and the files of its project", |o| {
        says(o, "User message", "a thread of one")
            && has_node(o, "Label value=\"in-one.txt\"")
            && has_node(o, "Tab \"one (idle)\"")
    });
    assert_eq!(running(&lapce).1, 2);

    let here = workspace_name(&lapce);
    lapce.click_node(&format!("TreeItem \"{here} (idle)\""));
    lapce.wait_for("the files of the first project", |o| {
        has_node(o, "Label value=\"notes.txt\"")
            && !has_node(o, "Label value=\"in-one.txt\"")
    });
    lapce.click_node("TreeItem \"one (idle)\"");
    lapce.wait_for("the other one as it was left", |o| {
        says(o, "User message", "a thread of one")
            && has_node(o, "Label value=\"in-one.txt\"")
    });
    assert_eq!(running(&lapce).1, 2, "its tab is shown again");

    lapce.click_node("Button \"New Thread in two\"");
    lapce.wait_for("a new thread of the third", |o| {
        has_node(o, "Label value=\"in-two.txt\"")
            && has_node(o, "Label value=\"Ready\"")
            && !says(o, "User message", "a thread of two")
    });
    assert_eq!(running(&lapce).1, 3);
}

pub fn an_agent_goes_on_while_another_project_is_shown() {
    let mut lapce = started();
    lapce.click_node("TreeItem \"a thread of one (idle)\"");
    lapce.wait_for("the thread", |o| {
        says(o, "User message", "a thread of one")
            && has_node(o, "Label value=\"Ready\"")
    });
    prompt(&mut lapce, "+until:go.txt");
    lapce.wait_for("it works", |o| {
        has_node(o, "TreeItem \"a thread of one (working)\"")
            && has_node(o, "TreeItem \"one (working)\"")
            && has_node(o, "Tab \"one (working)\"")
    });

    let here = workspace_name(&lapce);
    lapce.click_node(&format!("TreeItem \"{here} (idle)\""));
    lapce.wait_for("the other project says so too", |o| {
        has_node(o, "Label value=\"notes.txt\"")
            && has_node(o, "TreeItem \"a thread of one (working)\"")
    });
    std::fs::write(folder(&lapce.fixture, "one").join("go.txt"), "").unwrap();
    lapce.wait_for("it has ended unseen", |o| {
        has_node(o, "TreeItem \"a thread of one (unread)\"")
            && has_node(o, "TreeItem \"one (unread)\"")
            && has_node(o, "Tab \"one (unread)\"")
    });

    // What another bridge lists does not change it.
    lapce.click_node("Button \"Refresh Projects\"");
    lapce.settle();
    lapce.click_node("Tab \"one (unread)\"");
    lapce.wait_for("it is read", |o| {
        has_node(o, "TreeItem \"a thread of one (idle)\"")
            && has_node(o, "Tab \"one (idle)\"")
    });

    prompt(&mut lapce, "+permission");
    lapce.click_node(&format!("TreeItem \"{here} (idle)\""));
    lapce.wait_for("it waits for the user", |o| {
        has_node(o, "Tab \"one (waiting)\"")
            && has_node(o, "TreeItem \"one (waiting)\"")
    });
}

pub fn removing_a_project_asks_only_when_an_agent_works() {
    let mut lapce = started();
    let row = "TreeItem \"two (idle)\"";
    lapce.run_command("Projects: Focus");
    lapce.press_key("End", &[]);
    lapce.press_key("ArrowUp", &[]);
    lapce.press_key("ArrowUp", &[]);
    lapce.press_key("Delete", &[]);
    lapce.wait_for("it is gone", |o| !has_node(o, row));
    assert!(folder(&lapce.fixture, "two").join("in-two.txt").exists());

    lapce.click_node("TreeItem \"a thread of one (idle)\"");
    lapce.wait_for("the thread", |o| {
        says(o, "User message", "a thread of one")
            && has_node(o, "Label value=\"Ready\"")
    });
    prompt(&mut lapce, "+hold");
    lapce.wait_for("it works", |o| has_node(o, "TreeItem \"one (working)\""));
    lapce.run_command("Projects: Focus");
    lapce.press_key("Delete", &[]);
    lapce.wait_for("the question", |o| {
        o.contains("Remove one from Projects?") && o.contains("An agent still works")
    });
    lapce.click_node("Label value=\"Cancel\"");
    lapce.settle();
    assert!(has_node(&lapce.snapshot(), "TreeItem \"one (working)\""));

    lapce.run_command("Projects: Focus");
    lapce.press_key("Delete", &[]);
    lapce.wait_for("the question again", |o| {
        has_node(o, "Label value=\"Remove\"")
    });
    lapce.click_node("Label value=\"Remove\"");
    lapce.wait_for("its tab is closed", |o| {
        !has_node(o, "TreeItem \"one") && has_node(o, "Label value=\"notes.txt\"")
    });
    assert_eq!(running(&lapce).1, 1);
    assert!(folder(&lapce.fixture, "one").join("in-one.txt").exists());
}

pub fn threads_are_filtered_renamed_and_archived() {
    let mut lapce = started();
    // A page of settings keeps the focus among its own controls, but not from others.
    lapce.run_command("Open Settings");
    lapce.click_node("TextInput \"Filter threads\"");
    lapce.type_text("of tw");
    lapce.wait_for("the one that matches", |o| {
        has_node(o, "TreeItem \"a thread of two (idle)\"")
            && !has_node(o, "TreeItem \"a thread of one")
    });
    lapce.press_key("ArrowDown", &[]);
    lapce.settle();
    lapce.press_key("ArrowDown", &[]);
    lapce.press_key("F2", &[]);
    lapce.settle();
    lapce.press_command_key("a", &[]);
    lapce.type_text("a better title of two");
    lapce.press_key("Enter", &[]);
    lapce.wait_for("the new title", |o| {
        has_node(o, "TreeItem \"a better title of two (idle)\"")
    });
    lapce.press_key("Delete", &[]);
    lapce.wait_for("it is archived", |o| {
        !has_node(o, "TreeItem \"a better title of two")
    });
    let stored = threads::stored(&lapce).threads.pop().unwrap();
    assert_eq!(stored.title, "a better title of two");
    assert!(stored.archived);

    lapce.click_node("TextInput \"Filter threads\"");
    lapce.press_key("Escape", &[]);
    lapce.wait_for("all of them", |o| {
        has_node(o, "TreeItem \"a thread of one (idle)\"")
    });
}

pub fn more_threads_are_shown_on_demand() {
    let mut lapce = Lapce::start(threads::fixture(|fixture| {
        (0..12).fold(Stored::default(), |stored, n| {
            let (id, title) = (format!("t{n}"), format!("thread {n}"));
            stored.thread(fixture.workspace(), &id, &title)
        })
    }));
    lapce.wait_for("the first of them", |o| {
        has_node(o, "TreeItem \"Show More\"")
    });
    let threads = |lapce: &mut Lapce| {
        let rows = listed(lapce);
        rows.iter().filter(|row| row.starts_with("thread ")).count()
    };
    assert_eq!(threads(&mut lapce), 5);
    lapce.scroll_into_view("TreeItem \"Show More\"");
    lapce.click_node("TreeItem \"Show More\"");
    lapce.wait_for("no more are left", |o| {
        !has_node(o, "TreeItem \"Show More\"")
    });
    assert_eq!(threads(&mut lapce), 12);
}

pub fn projects_are_moved_folded_and_kept() {
    let mut lapce = started();
    let here = workspace_name(&lapce);
    lapce.run_command("Projects: Focus");
    // From the workspace over its thread to the project `one`.
    lapce.press_key("ArrowDown", &[]);
    lapce.press_key("ArrowDown", &[]);
    lapce.press_key("ArrowLeft", &[]);
    lapce.wait_for("it is folded", |o| {
        !has_node(o, "TreeItem \"a thread of one")
    });
    lapce.press_key("ArrowUp", &["alt"]);
    lapce.settle();
    let names = |lapce: &mut Lapce| {
        let mut rows = listed(lapce);
        rows.retain(|row| !row.starts_with("a thread"));
        rows
    };
    assert_eq!(names(&mut lapce), ["one", &here, "two", "gone"]);

    let row = |lapce: &mut Lapce, name: &str| {
        let outline = lapce.snapshot();
        let row = find_node(&outline, &format!("TreeItem \"{name} ("));
        row.and_then(bounds).unwrap()
    };
    let (from, to) = (row(&mut lapce, "two"), row(&mut lapce, "one"));
    // To its upper half.
    drag(&mut lapce, from, (to.0, to.1, to.2, to.3 / 2.0), 0.5);
    assert_eq!(names(&mut lapce), ["two", "one", &here, "gone"]);

    let mut lapce = restarted(lapce, |_| {});
    assert_eq!(names(&mut lapce), ["two", "one", &here, "gone"]);
    lapce.wait_for("the threads", |o| {
        has_node(o, "TreeItem \"a thread of two (idle)\"")
            && !has_node(o, "TreeItem \"a thread of one")
    });
}

pub fn the_projects_are_resized_by_their_edge() {
    let mut lapce = Lapce::start(two_files());
    lapce.settle();
    let edge = |lapce: &mut Lapce| {
        let (_, y, _, _) = lapce.node_bounds("Label value=\"File Explorer\"");
        // The header has some space over its name.
        y - 7.0
    };
    let before = edge(&mut lapce);
    let moved = |lapce: &mut Lapce, from: f64, to: f64| {
        drag(lapce, (100.0, from, 0.0, 0.0), (100.0, to, 0.0, 0.0), 0.0);
        edge(lapce)
    };
    let after = moved(&mut lapce, before, before + 100.0);
    assert!((after - before - 100.0).abs() <= 2.0, "{before} {after}");
    let least = moved(&mut lapce, after, 0.0);
    assert!(least < before, "{least} {before}");
    let last = moved(&mut lapce, least, least + 60.0);

    let mut lapce = restarted(lapce, |_| {});
    assert!((edge(&mut lapce) - last).abs() <= 1.0);
    let projects = lapce.node_bounds("Label value=\"Projects\"");
    lapce.click_at(projects.0 + 5.0, projects.1 + 5.0);
    lapce.settle();
    assert!(edge(&mut lapce) < last - 60.0, "it is folded");
    let info = stored_projects(&lapce.fixture);
    assert_eq!(info["open"], false);
}

pub fn only_the_shown_project_runs_after_a_restart() {
    let mut lapce = started();
    lapce.click_node("TreeItem \"one (idle)\"");
    lapce.wait_for("the second", |o| has_node(o, "Label value=\"in-one.txt\""));
    lapce.click_node("TreeItem \"two (idle)\"");
    lapce.wait_for("the third", |o| has_node(o, "Label value=\"in-two.txt\""));
    lapce.click_node("TreeItem \"one (idle)\"");
    lapce.wait_for("the second", |o| has_node(o, "Label value=\"in-one.txt\""));
    assert_eq!(running(&lapce).1, 3);
    lapce.fixture = lapce.fixture.clone().restores();

    let mut lapce = restarted(lapce, |_| {});
    lapce.wait_for("the one that was shown", |o| {
        has_node(o, "Label value=\"in-one.txt\"")
            && has_node(o, "TreeItem \"two (idle)\"")
    });
    assert_eq!(running(&lapce).1, 1);
}

pub fn a_folder_that_is_opened_becomes_a_project() {
    let mut lapce = Lapce::start(two_files().file("inside/c.txt", "gamma\n"));
    lapce.settle();
    let here = workspace_name(&lapce);
    assert_eq!(listed(&mut lapce), [here.clone()]);
    let show = |lapce: &mut Lapce, path: PathBuf| {
        lapce.with_app(move |app| {
            use app_types::workspace::ShowThread;
            use lapce::command::WindowCommand;
            let tab = app.active_window_tab().unwrap();
            let command = WindowCommand::ShowProject {
                path,
                then: ShowThread::Last,
            };
            tab.common.window_common.window_command.send(command);
        });
    };
    // A slash at the end makes no other project of it.
    let inside = lapce.fixture.workspace().join("inside/");
    show(&mut lapce, inside.clone());
    lapce.wait_for("its files", |o| has_node(o, "Label value=\"c.txt\""));
    show(&mut lapce, inside);
    lapce.settle();
    assert_eq!(listed(&mut lapce), [here.as_str(), "inside"]);
    assert_eq!(running(&lapce).1, 2);

    show(&mut lapce, Path::new("/no/such/folder").into());
    lapce.wait_for("that it is not there", |o| {
        o.contains("The folder /no/such/folder is not there.")
    });
    assert_eq!(running(&lapce).1, 2);
}

pub fn the_title_bar_counts_the_changed_lines() {
    let fixture = Fixture::new().file("a.txt", "one\ntwo\nthree\n").git(
        "main",
        &[("a.txt", "one\n2\nthree\n"), ("new.txt", "1\n2\n")],
    );
    let mut lapce = Lapce::start(fixture);
    let button = "Button \"Uncommitted Changes: 3 added, 1 removed\"";
    lapce.wait_for("the counts", |o| {
        has_node(o, button)
            && has_node(o, "Label value=\"+3\"")
            && has_node(o, "Label value=\"-1\"")
    });
    lapce.click_node(button);
    lapce.wait_for("Source Control", |o| {
        o.contains("ListBoxOption") && o.contains("new.txt")
    });
    // Only the lines are other ones now, not the files.
    std::fs::write(lapce.fixture.workspace().join("new.txt"), "1\n").unwrap();
    lapce.wait_for("the new counts", |o| has_node(o, "Label value=\"+2\""));
}

pub fn settings_with_the_open_editors_of_before_are_read() {
    let settings = "[ui]\nopen-editors-visible = true\nfont-size = 14\n";
    let mut lapce = Lapce::start(two_files().settings(settings));
    lapce.settle();
    let outline = lapce.snapshot();
    assert!(!outline.contains("Open Editors"), "{outline}");
    assert!(has_node(&outline, "Label value=\"Projects\""), "{outline}");
}
