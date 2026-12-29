//! The layers of the workspace's crates. A crate may depend on crates of its own layer and of
//! the layers below, never on one above: editing a crate then rebuilds only what is above it.

use std::collections::BTreeMap;

use crate::workspace::Workspace;

/// Each workspace crate's layer, by package name. A new crate gets a line here.
///
/// - 0, backend: what the proxy is built from, Claude (`sidecar/crate`), the settings as data. No UI.
/// - 1, foundation: plain data and text helpers the UI crates share, the model of the window with
///   the trait of its backend, the journal. No GPUI.
/// - 2, base UI: the state of the window, small shared widgets.
/// - 3, domain: one part of the window each, with its views.
/// - 4, shell: the window, which puts the parts together.
/// - 5, app: the start-up and the binary.
const LAYERS: [(&str, u8); 42] = [
    ("buffer", 0),
    ("claude-agent", 0),
    ("encoding", 0),
    ("grammars", 0),
    ("http_client", 0),
    ("language", 0),
    ("meta", 0),
    ("paths", 0),
    ("plugin_host", 0),
    ("proxy", 0),
    ("pty", 0),
    ("release_channel", 0),
    ("rpc", 0),
    ("settings", 0),
    ("app_types", 1),
    ("backend", 1),
    ("diagnostics", 1),
    ("domain", 1),
    ("math", 1),
    ("mermaid", 1),
    ("mock_backend", 1),
    ("pages", 1),
    ("store", 1),
    ("text_util", 1),
    ("workflow", 1),
    ("app_state", 2),
    ("document", 2),
    ("ui", 2),
    ("diff_view", 3),
    ("file_view", 3),
    ("overview", 3),
    ("page_view", 3),
    ("problems_view", 3),
    ("project_view", 3),
    ("settings_view", 3),
    ("sidebar", 3),
    ("terminal", 2),
    ("terminal_view", 3),
    ("thread_view", 3),
    ("workflow_view", 3),
    ("workbench", 4),
    ("app", 5),
];

/// What is wrong by the layers, one line for each fault.
pub(crate) fn faults(workspace: &Workspace) -> Vec<String> {
    let dependencies = workspace
        .crates
        .values()
        .map(|of| (of.name.as_str(), of.deps.as_slice()))
        .collect();
    faults_of(&dependencies, &BTreeMap::from(LAYERS))
}

fn faults_of(
    dependencies: &BTreeMap<&str, &[String]>,
    layers: &BTreeMap<&str, u8>,
) -> Vec<String> {
    let mut faults = Vec::new();
    for name in layers.keys() {
        if !dependencies.contains_key(name) {
            faults.push(format!(
                "LAYERS jmenuje „{name}“, takový crate ve workspace není. Oprava: smaž jeho řádek \
                 v xtask/src/layers.rs."
            ));
        }
    }
    for (name, on) in dependencies {
        let Some(own) = layers.get(name) else {
            faults.push(format!(
                "crate „{name}“ nemá vrstvu. Oprava: přidej ho do LAYERS v xtask/src/layers.rs, do \
                 nejnižší vrstvy nad vším, na čem závisí."
            ));
            continue;
        };
        for dependency in *on {
            if let Some(other) = layers.get(dependency.as_str())
                && other > own
            {
                faults.push(format!(
                    "„{name}“ (vrstva {own}) závisí na „{dependency}“ (vrstva {other}). Oprava: co \
                     z vyšší vrstvy potřebuje, ať dostane jako hodnotu, funkci nebo trait."
                ));
            }
        }
    }
    faults
}

#[cfg(test)]
mod tests {
    use super::*;

    fn faults_in(dependencies: &[(&str, &[&str])]) -> Vec<String> {
        let owned: Vec<(&str, Vec<String>)> = dependencies
            .iter()
            .map(|(name, on)| (*name, on.iter().map(ToString::to_string).collect()))
            .collect();
        let dependencies = owned.iter().map(|(name, on)| (*name, &on[..])).collect();
        faults_of(&dependencies, &BTreeMap::from([("low", 0), ("high", 1)]))
    }

    #[test]
    fn a_crate_may_depend_on_its_layer_and_those_below() {
        let faults = faults_in(&[("low", &["low"]), ("high", &["low", "high"])]);
        assert!(faults.is_empty(), "{faults:?}");
    }

    #[test]
    fn each_kind_of_fault_is_named() {
        let faults = faults_in(&[("low", &["high"]), ("new", &[])]);
        let has = |text: &str| faults.iter().any(|fault| fault.contains(text));
        assert_eq!(faults.len(), 3, "{faults:?}");
        assert!(has("LAYERS jmenuje „high“"), "{faults:?}");
        assert!(
            has("„low“ (vrstva 0) závisí na „high“ (vrstva 1)"),
            "{faults:?}"
        );
        assert!(has("„new“ nemá vrstvu"), "{faults:?}");
    }
}
