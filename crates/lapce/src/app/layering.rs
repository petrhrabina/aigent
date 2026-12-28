//! The layers of the workspace's crates. A crate may depend on crates of its own layer and of
//! the layers below, never on one above: editing a crate then rebuilds only what is above it.

use std::collections::BTreeMap;

/// Each workspace crate's layer, by package name. A new crate gets a line here.
///
/// - 0, backend: what the proxy process is built from. No UI.
/// - 1, foundation: plain data and text helpers the UI crates share. No views.
/// - 2, base UI: the settings and themes, the commands, the key handling, small shared widgets.
/// - 3, domain: one part of the editor each, with its data and its views.
/// - 4, shell: the window tab, which puts the parts together.
/// - 5, app: the windows, the start-up and the binary. Only it depends on the shell.
const LAYERS: [(&str, u8); 38] = [
    ("agent", 0),
    ("agent_ui", 3),
    ("acp", 0),
    ("markdown_view", 3),
    ("markdown", 1),
    ("math", 1),
    ("mermaid", 1),
    ("bridge", 0),
    ("buffer", 0),
    ("encoding", 0),
    ("http_client", 0),
    ("jsonrpc", 0),
    ("language", 0),
    ("meta", 0),
    ("paths", 0),
    ("plugin_host", 0),
    ("proxy", 0),
    ("pty", 0),
    ("release_channel", 0),
    ("rpc", 0),
    ("app_types", 1),
    ("find", 1),
    ("text_util", 1),
    ("command", 2),
    ("keypress", 2),
    ("settings", 2),
    ("tip", 2),
    ("ui", 2),
    ("common", 3),
    ("completion", 3),
    ("db", 3),
    ("debugger", 3),
    ("editor", 3),
    ("terminal", 3),
    ("terminal_view", 3),
    ("workflow_ui", 3),
    ("workbench", 4),
    ("lapce", 5),
];

/// The crate only the app may depend on.
const SHELL: &str = "workbench";
/// The crate that may depend on [`SHELL`].
const APP: &str = "lapce";

/// The workspace's crates by package name, each with the workspace crates it depends on: its
/// dependencies, build dependencies and those of a target, not its dev-dependencies.
fn workspace_dependencies() -> BTreeMap<String, Vec<String>> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let manifest = |path: String| -> toml::Table {
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("{path}: {err}"));
        text.parse().unwrap_or_else(|err| panic!("{path}: {err}"))
    };
    // The crates are looked for in `crates/`, so the workspace must have them nowhere else.
    let workspace = manifest(format!("{root}/Cargo.toml"));
    let members = workspace["workspace"]["members"].as_array().unwrap();
    assert_eq!(members.len(), 1, "{members:?}");
    assert_eq!(members[0].as_str(), Some("crates/*"));

    let mut manifests = BTreeMap::new();
    for entry in std::fs::read_dir(format!("{root}/crates")).unwrap() {
        let path = entry.unwrap().path().join("Cargo.toml");
        if !path.is_file() {
            continue;
        }
        let manifest = manifest(path.display().to_string());
        let name = manifest["package"]["name"].as_str().unwrap().to_string();
        manifests.insert(name, manifest);
    }

    /// The packages a dependency table names: a key, or its `package` if it is renamed.
    fn packages(table: Option<&toml::Value>, into: &mut Vec<String>) {
        let Some(table) = table.and_then(|table| table.as_table()) else {
            return;
        };
        for (key, value) in table {
            let package = value
                .get("package")
                .and_then(|package| package.as_str())
                .unwrap_or(key);
            into.push(package.to_string());
        }
    }

    let mut dependencies = BTreeMap::new();
    for (name, manifest) in &manifests {
        let mut named = Vec::new();
        for kind in ["dependencies", "build-dependencies"] {
            packages(manifest.get(kind), &mut named);
            let targets =
                manifest.get("target").and_then(|target| target.as_table());
            for target in targets.into_iter().flat_map(|targets| targets.values()) {
                packages(target.get(kind), &mut named);
            }
        }
        named.retain(|package| manifests.contains_key(package));
        named.sort();
        named.dedup();
        dependencies.insert(name.clone(), named);
    }
    dependencies
}

fn layer(name: &str) -> Option<u8> {
    LAYERS
        .iter()
        .find(|(listed, _)| *listed == name)
        .map(|(_, layer)| *layer)
}

/// What is wrong with `dependencies` by the layers, one line for each fault.
fn faults(dependencies: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let mut faults = Vec::new();
    for name in dependencies.keys() {
        if layer(name).is_none() {
            faults.push(format!(
                "the workspace crate `{name}` has no layer: add a line for it to LAYERS in \
                 crates/lapce/src/app/layering.rs, in the lowest layer that is above every \
                 workspace crate it depends on"
            ));
        }
    }
    for (name, _) in LAYERS {
        if !dependencies.contains_key(name) {
            faults.push(format!(
                "LAYERS names `{name}`, which is not a workspace crate: remove its line"
            ));
        }
    }
    for (name, named) in dependencies {
        let Some(own) = layer(name) else { continue };
        for dependency in named {
            let Some(other) = layer(dependency) else {
                continue;
            };
            if other > own {
                faults.push(format!(
                    "`{name}` (layer {own}) depends on `{dependency}` (layer {other}), a \
                     crate of a higher layer"
                ));
            }
            if dependency == SHELL && name != APP {
                faults.push(format!(
                    "`{name}` depends on `{SHELL}`: only `{APP}` may, a part of the editor \
                     takes what it needs from the shell as a value, a function or a trait"
                ));
            }
        }
    }
    faults
}

/// No workspace crate depends on a crate of a higher layer, and only the app depends on the
/// shell.
#[test]
fn no_workspace_crate_depends_on_a_higher_layer() {
    let dependencies = workspace_dependencies();
    assert!(dependencies.len() >= 4, "{dependencies:?}");
    let faults = faults(&dependencies);
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// The check finds each kind of fault: a crate with no layer, a line for a crate that is gone,
/// a dependency on a higher layer and one on the shell.
#[test]
fn the_layer_check_names_each_fault() {
    let mut dependencies = workspace_dependencies();
    dependencies.insert("a_new_crate".to_string(), Vec::new());
    dependencies.remove("find");
    dependencies
        .get_mut("settings")
        .unwrap()
        .push("editor".to_string());
    dependencies
        .get_mut("editor")
        .unwrap()
        .push("workbench".to_string());
    let faults = faults(&dependencies);
    let has = |text: &str| faults.iter().any(|fault| fault.contains(text));
    assert!(has("`a_new_crate` has no layer"), "{faults:?}");
    assert!(has("LAYERS names `find`"), "{faults:?}");
    assert!(
        has("`settings` (layer 2) depends on `editor` (layer 3)"),
        "{faults:?}"
    );
    assert!(has("`editor` depends on `workbench`"), "{faults:?}");
}
