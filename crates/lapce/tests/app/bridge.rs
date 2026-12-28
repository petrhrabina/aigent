//! The bridge, with the fake one of the `bridge` crate in place of the real one: its process is
//! started by the proxy as the real one's is, and talks to no service.

use bridge::fake_bridge::{EXIT_MARKER_ENV, EXIT_MARKER_TEXT};

use crate::driver::{Fixture, Lapce, has_node, logged};

/// The fake bridge, built with the tests.
const FAKE_BRIDGE: &str = env!("CARGO_BIN_EXE_lapce_fake_bridge");

pub fn its_status_starts_the_bridge_which_stops_with_the_window() {
    let fixture = Fixture::new();
    let marker = fixture.profile().join("bridge-stopped");
    let fixture = fixture.settings(&format!(
        "[bridge]\ncommand = '{FAKE_BRIDGE}'\n[bridge.env]\n{EXIT_MARKER_ENV} = '{}'\n",
        marker.display()
    ));
    // The projects need it to list their threads, but not while they are folded.
    let projects = fixture.profile().join("config/db/projects");
    std::fs::write(projects, r#"{"open": false}"#).unwrap();
    let mut lapce = Lapce::start(fixture);
    lapce.settle();
    let profile = lapce.fixture.profile().to_path_buf();
    assert!(
        !logged(&profile).contains("bridge: started"),
        "no bridge runs before it is needed"
    );

    lapce.run_command("Show Bridge Status");
    lapce.wait_for("what the bridge is", |o| {
        o.contains("Fake bridge") && o.contains("agent, docs, workflow")
    });
    assert!(!marker.exists(), "the bridge runs");

    lapce.close_the_last_window_by_request();
    let stopped = marker.clone();
    lapce.wait_until("the bridge leaves as asked", move || stopped.exists());
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), EXIT_MARKER_TEXT);
}

pub fn a_bridge_that_is_not_set_up_is_told() {
    let mut lapce = Lapce::start(Fixture::new());
    lapce.settle();
    lapce.run_command("Show Bridge Status");
    lapce.wait_for("why there is no bridge", |o| {
        has_node(o, "Label value=\"the bridge is not set up")
    });
}
