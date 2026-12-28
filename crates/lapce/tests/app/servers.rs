//! When language servers are asked, and what they tell the user.

use lsp_types::MessageType;

use crate::{
    driver::{Fixture, Lapce, has_node},
    language_server::Script,
    tests::{messages, open_confirmed, read_first_tab},
};

/// A caret that moves in a file asks for the other places of what is at it.
pub fn a_server_is_not_asked_about_a_file_of_another_language() {
    let fixture = Fixture::new()
        .file("a.txt", "alpha alpha\n")
        .file("b.md", "beta beta\n")
        .language_server(Script::new().highlights());
    let mut lapce = Lapce::start(fixture);
    let asked = |fixture: &Fixture, file: &str| {
        fixture.server_received().iter().any(|message| {
            let uri = message["params"]["textDocument"]["uri"].as_str();
            message["method"] == "textDocument/documentHighlight"
                && uri.is_some_and(|uri| uri.ends_with(file))
        })
    };
    let fixture = lapce.fixture.clone();
    open_confirmed(&mut lapce, "b.md");
    lapce.press_key("ArrowRight", &[]);
    lapce.settle();
    // Asked after that, so the other would have come before.
    open_confirmed(&mut lapce, "a.txt");
    lapce.press_key("ArrowRight", &[]);
    lapce.wait_until("the server is asked about its file", || {
        asked(&fixture, "a.txt")
    });
    assert!(!asked(&fixture, "b.md"), "{:?}", fixture.server_received());
}

/// rust-analyzer tells first that it finds no project, then the same and what comes of it.
pub fn a_state_that_goes_on_is_one_message() {
    let script = Script::new()
        .state("warning", "No project is found.")
        .state("error", "No project is found.\n\nNothing is loaded.");
    let fixture = Fixture::new()
        .file("a.txt", "alpha\n")
        .language_server(script);
    let mut lapce = Lapce::start(fixture);
    lapce.wait_for("the second state", |o| o.contains("Nothing is loaded."));
    lapce.settle();
    // Aigent tells of its own that it is offline.
    let mut told = messages(&lapce);
    told.retain(|message| message.contains("project"));
    assert_eq!(told, ["No project is found.\n\nNothing is loaded."]);
}

pub fn a_state_that_is_a_warning_is_no_error() {
    let script = Script::new().state("warning", "No project is found.");
    let fixture = Fixture::new()
        .file("a.txt", "alpha\n")
        .language_server(script);
    let mut lapce = Lapce::start(fixture);
    lapce.wait_for("the state", |o| {
        has_node(o, "Label value=\"No project is found.\"")
    });
    let kinds = read_first_tab(&lapce, |tab| {
        use floem::reactive::SignalWith;
        let kind =
            |message: &workbench::window_tab::WindowMessage| message.message.typ;
        tab.messages.with_untracked(|messages| {
            let of_server = messages
                .iter()
                .filter(|message| message.message.message.contains("project"));
            of_server.map(kind).collect::<Vec<_>>()
        })
    });
    assert_eq!(kinds, [MessageType::WARNING]);
}
