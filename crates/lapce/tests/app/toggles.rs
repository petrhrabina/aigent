//! The commands that give a column or a panel the focus, and hide it when it has it: from the
//! palette, which takes the focus itself, and by a key.

use crate::{
    driver::{Lapce, has_node},
    projects::with_projects,
    threads,
};

const KEYS: &str = "\
[[keymaps]]
command = \"toggle_agent_focus\"
key = \"Ctrl+Alt+1\"
[[keymaps]]
command = \"toggle_file_explorer_focus\"
key = \"Ctrl+Alt+2\"
[[keymaps]]
command = \"toggle_workflows_focus\"
key = \"Ctrl+Alt+3\"
[[keymaps]]
command = \"toggle_search_focus\"
key = \"Ctrl+Alt+4\"
";

/// Whether `group` is shown.
fn shows(lapce: &mut Lapce, group: &str) -> bool {
    lapce.settle();
    has_node(&lapce.snapshot(), &format!("Group \"{group}\""))
}

/// Focuses what `focus` does, and hides and shows it again both ways.
fn toggles(group: &str, command: &str, key: &str, focus: impl Fn(&mut Lapce)) {
    let fixture = threads::fixture(|_| Default::default());
    let mut lapce = Lapce::start(with_projects(fixture.keymaps(KEYS)));
    lapce.settle();
    focus(&mut lapce);
    assert!(shows(&mut lapce, group), "{group} is focused");
    lapce.run_command(command);
    assert!(!shows(&mut lapce, group), "hidden from the palette");
    lapce.run_command(command);
    assert!(shows(&mut lapce, group), "shown from the palette");
    lapce.press_key(key, &["ctrl", "alt"]);
    assert!(!shows(&mut lapce, group), "hidden by the key");
    lapce.press_key(key, &["ctrl", "alt"]);
    assert!(shows(&mut lapce, group), "shown by the key");

    // One that does not have the focus gets it and is not hidden.
    lapce.focus_terminal();
    lapce.run_command(command);
    assert!(shows(&mut lapce, group), "focused from the terminal");
    lapce.run_command(command);
    assert!(!shows(&mut lapce, group), "and hidden");
}

pub fn the_agent_is_hidden_by_what_shows_it() {
    toggles("Agent", "Toggle Agent Focus", "1", |lapce| {
        lapce.run_command("Toggle Agent Focus");
    });
}

pub fn the_projects_are_hidden_with_their_panel() {
    toggles(
        "File Explorer",
        "Toggle File Explorer Focus",
        "2",
        |lapce| {
            lapce.run_command("Projects: Focus");
        },
    );
}

pub fn the_workflows_are_hidden_by_what_shows_them() {
    toggles("Workflows", "Toggle Workflows Focus", "3", |lapce| {
        lapce.run_command("Toggle Workflows Focus");
    });
}

pub fn the_search_is_hidden_by_what_shows_it() {
    toggles("Search", "Toggle Search Focus", "4", |lapce| {
        lapce.run_command("Toggle Search Focus");
    });
}
