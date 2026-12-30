//! Which crate may depend on which, and what a crate may not be called: `docs/architecture.md`.
//!
//! A part of the application (`git`, `search`) knows nothing of the window, the crate that draws it
//! (`git_view`) reads it and no other drawing. What a crate is says its name, so a new one needs no
//! line here.

use std::collections::BTreeMap;

use crate::workspace::Workspace;

/// Names that do not say why a crate exists, so anything ends in it. Also as the last word of a longer
/// name, such as `text_utils`.
const EMPTY_NAMES: [&str; 12] = [
    "base", "common", "core", "domain", "helper", "helpers", "misc", "shared",
    "types", "util", "utils", "backend",
];

/// Where a crate is on the way from data to the application. A crate depends on lower steps only, and
/// parts on each other too.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    /// Data, rules and state, with nothing of the window.
    Part,
    /// What all drawing shares: `ui`.
    Look,
    /// The state of the window, which joins the parts: `window`.
    State,
    /// The made-up parts for the tests of the window: `fake_world`.
    World,
    /// The drawing of one part: `*_view`.
    View,
    /// The drawing of a part that has rows of others in it: `project_view`.
    Page,
    /// Put together from views: `sidebar`, `overview`.
    Panel,
    /// The shell of the window: `workbench`.
    Shell,
    /// The binary: `app`.
    App,
}

impl Step {
    fn of(name: &str) -> Self {
        match name {
            "ui" => Self::Look,
            "window" => Self::State,
            "fake_world" => Self::World,
            "project_view" => Self::Page,
            "sidebar" | "overview" => Self::Panel,
            "workbench" => Self::Shell,
            "app" => Self::App,
            name if name.ends_with("_view") => Self::View,
            _ => Self::Part,
        }
    }

    fn may_use(self, other: Self) -> bool {
        other < self || (self == Self::Part && other == Self::Part)
    }
}

/// A fault: the rule, what is wrong, and how to mend it.
pub(crate) struct Fault {
    pub(crate) rule: &'static str,
    pub(crate) what: String,
    pub(crate) how: &'static str,
}

pub(crate) fn faults(workspace: &Workspace) -> Vec<Fault> {
    let crates = workspace.crates.values();
    faults_of(
        &crates
            .map(|of| (of.name.as_str(), of.deps.as_slice()))
            .collect(),
    )
}

fn faults_of(dependencies: &BTreeMap<&str, &[String]>) -> Vec<Fault> {
    let mut faults = Vec::new();
    for (name, on) in dependencies {
        let last = name.rsplit('_').next().unwrap_or(name);
        if EMPTY_NAMES.contains(&last) {
            faults.push(Fault {
                rule: "crate-name",
                what: (*name).to_string(),
                how: "jméno neříká, proč crate existuje. Pojmenuj ho podle části aplikace",
            });
        }
        let wrong = on.iter().filter(|other| {
            let is_ours = dependencies.contains_key(other.as_str());
            is_ours && other != name && !Step::of(name).may_use(Step::of(other))
        });
        faults.extend(wrong.map(|other| Fault {
            rule: "crate-direction",
            what: format!("{name} {other}"),
            how: "první crate smí znát jen části a to, z čeho je složený. Co potřebuje, ať dostane \
                  jako hodnotu, funkci, trait nebo entitu části",
        }));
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
        let faults = faults_of(&dependencies).into_iter();
        faults
            .map(|it| format!("{} {}", it.rule, it.what))
            .collect()
    }

    #[test]
    fn the_window_knows_the_parts() {
        let faults = faults_in(&[
            ("fs", &[]),
            ("git", &["fs"]),
            ("ui", &["git"]),
            ("git_view", &["git", "ui"]),
            ("sidebar", &["git_view", "ui"]),
            ("workbench", &["sidebar", "git_view", "git"]),
            ("app", &["workbench", "git"]),
        ]);
        assert_eq!(faults, [] as [String; 0]);
    }

    #[test]
    fn a_part_knows_no_window_and_a_view_no_other_view() {
        let faults = faults_in(&[
            ("git", &["ui", "git_view", "serde"]),
            ("git_view", &["search_view", "workbench"]),
            ("search_view", &[]),
            ("ui", &["git_view"]),
            ("workbench", &["app"]),
            ("app", &[]),
        ]);
        assert_eq!(
            faults,
            [
                "crate-direction git ui",
                "crate-direction git git_view",
                "crate-direction git_view search_view",
                "crate-direction git_view workbench",
                "crate-direction ui git_view",
                "crate-direction workbench app",
            ]
        );
    }

    #[test]
    fn the_state_of_the_window_joins_the_parts_and_a_page_has_rows_of_others() {
        let faults = faults_in(&[
            ("git", &["window"]),
            ("ui", &["window"]),
            ("window", &["git"]),
            ("fake_world", &["git", "window"]),
            ("thread_view", &["window", "ui", "project_view"]),
            ("project_view", &["thread_view", "window"]),
            ("overview", &["project_view", "thread_view"]),
        ]);
        assert_eq!(
            faults,
            [
                "crate-direction git window",
                "crate-direction thread_view project_view",
                "crate-direction ui window",
            ]
        );
    }

    #[test]
    fn a_name_has_to_say_something() {
        let faults =
            faults_in(&[("domain", &[]), ("text_util", &[]), ("fuzzy", &[])]);
        assert_eq!(faults, ["crate-name domain", "crate-name text_util"]);
    }
}
