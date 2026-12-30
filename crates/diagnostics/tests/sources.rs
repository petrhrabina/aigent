//! Whose logs reach the journal. Alone in its process, as the subscriber and the home folder are
//! one for the whole of it.

use std::fs;

use grammars::{Grammars, Release};
use language::Language;
use paths::Directory;
use process::Environment;
use serde_json::{Value, json};

/// A second `tracing` among the dependencies would have a subscriber of its own, and the logs of
/// all that use it would be lost.
#[test]
fn logs_of_the_backend_of_libraries_and_of_the_window_meet_in_one_file() {
    let home = tempfile::tempdir().unwrap();
    Directory::set_home(home.path()).unwrap();
    let logs = Directory::logs_directory().unwrap();
    let diagnostics = diagnostics::init(&logs, json!({})).unwrap();

    // A crate of the backend: it tells what it loads and that the file is no library.
    let library = format!("libtree-sitter-vue{}", std::env::consts::DLL_SUFFIX);
    let folder = Directory::grammars_directory().unwrap();
    let release = Release::current("test", Environment::inherited());
    fs::create_dir(folder.join(release.name)).unwrap();
    fs::write(folder.join(release.name).join(library), "no library").unwrap();
    let vue = Language::called("vue").unwrap();
    assert!(Grammars::new(folder, release).load(vue).is_err());
    // GPUI writes by `log`, gpui-kit and our crates by `tracing`.
    log::error!(target: "gpui::window", "from log");
    tracing::error!(target: "gpui_component::root", "from tracing");
    tracing::debug!(target: "workbench::palette", "from the window");

    let text = fs::read_to_string(diagnostics.run_file()).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let has = |target: &str, level: &str, message: &str| {
        lines.iter().any(|line| {
            line["target"] == target
                && line["level"] == level
                && line["message"].as_str().unwrap().contains(message)
        })
    };
    assert!(has("grammars", "DEBUG", "a grammar is loaded"), "{text}");
    assert!(has("grammars", "ERROR", "a grammar is broken"), "{text}");
    assert!(has("gpui::window", "ERROR", "from log"), "{text}");
    assert!(
        has("gpui_component::root", "ERROR", "from tracing"),
        "{text}"
    );
    assert!(
        has("workbench::palette", "DEBUG", "from the window"),
        "{text}"
    );

    let problems = fs::read_to_string(logs.join("problems.jsonl")).unwrap();
    for told in ["a grammar is broken", "from log", "from tracing"] {
        assert!(problems.contains(told), "{told}: {problems}");
    }
}
