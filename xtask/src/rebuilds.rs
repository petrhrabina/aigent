//! What builds again after a change of a crate: the rule `rebuild-count`.
//!
//! A change of a crate builds again all that depend on it, directly or not. How many those are for each
//! crate is in `xtask/rebuilds.txt`, and the number may only go down. A line is the crate, the number
//! and the names, so that a higher number can say which crates are new and by which dependency they
//! came.
//!
//! The dependencies are those that `cargo build` of the application follows: normal and build ones. A
//! dev-dependency does not count: a change builds again the tests of who has it, not its library, and
//! nothing that stands on that library.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};

use crate::graph;

pub(crate) const FILE: &str = "xtask/rebuilds.txt";

/// For each crate the others that build again after its change.
pub(crate) type Rebuilt = BTreeMap<String, BTreeSet<String>>;

/// The crates of the workspace with what each needs to build.
pub(crate) type Dependencies<'a> = BTreeMap<&'a str, &'a [String]>;

/// How the crates stand against the file.
#[derive(Default)]
pub(crate) struct Verdict {
    /// What builds more than the file says, or is not in it: a message for each crate.
    pub(crate) worse: Vec<String>,
    /// The crates that have got a line.
    pub(crate) added: Vec<String>,
    /// The lines that the file is to have.
    pub(crate) lines: BTreeSet<String>,
}

pub(crate) fn rebuilt(dependencies: &Dependencies) -> Rebuilt {
    let mut users: Rebuilt = dependencies
        .keys()
        .map(|name| ((*name).to_string(), BTreeSet::new()))
        .collect();
    for (name, on) in dependencies {
        for other in on.iter().filter(|other| other != name) {
            if let Some(of) = users.get_mut(other) {
                of.insert((*name).to_string());
            }
        }
    }
    let mut all = Rebuilt::new();
    for name in users.keys() {
        let found = graph::reached(name, |at| users[at].iter());
        let others = found.into_iter().filter(|other| *other != name);
        all.insert(name.clone(), others.cloned().collect());
    }
    all
}

/// What the lines of the file say.
pub(crate) fn parse<'a>(lines: impl Iterator<Item = &'a str>) -> Result<Rebuilt> {
    let mut known = Rebuilt::new();
    for line in lines {
        let mut words = line.split(' ');
        let name = words.next().unwrap_or_default();
        let count: usize = words
            .next()
            .and_then(|word| word.parse().ok())
            .with_context(|| format!("„{line}“ has no number after the crate"))?;
        let names: BTreeSet<String> = words.map(str::to_string).collect();
        ensure!(
            names.len() == count,
            "„{line}“ names {} crates, not {count}",
            names.len()
        );
        known.insert(name.to_string(), names);
    }
    Ok(known)
}

/// The file written anew, whatever it said.
pub(crate) fn anew(now: &Rebuilt) -> Verdict {
    Verdict {
        lines: now.iter().map(|(name, names)| line(name, names)).collect(),
        ..Verdict::default()
    }
}

/// `now` against what the file knows. A lower number is written, a higher one is worse and its line
/// stays. A crate that the file does not know is worse, unless `add`: then it gets a line and joins
/// the lines of what it stands on. A crate that is no more loses its line.
pub(crate) fn judge(
    known: &Rebuilt,
    now: &Rebuilt,
    dependencies: &Dependencies,
    add: bool,
) -> Verdict {
    let mut verdict = Verdict::default();
    for (name, names) in now {
        let Some(before) = known.get(name) else {
            if add {
                verdict.added.push(format!(
                    "rebuild-count {name}: nový crate má řádek v {FILE}, po jeho změně se znovu \
                     přeloží {} crates.",
                    names.len()
                ));
                verdict.lines.insert(line(name, names));
            } else {
                verdict.worse.push(format!(
                    "rebuild-count {name}: crate nemá řádek v {FILE}. Oprava: task \
                     checks:lint:structure:fix."
                ));
            }
            continue;
        };
        // A crate without a line is said once, at its own name.
        let settled: BTreeSet<String> = names
            .iter()
            .filter(|other| known.contains_key(*other))
            .cloned()
            .collect();
        if settled.len() > before.len() {
            let new: Vec<String> = settled
                .difference(before)
                .map(|other| came(other, name, before, names, dependencies))
                .collect();
            verdict.worse.push(format!(
                "rebuild-count {name}: po jeho změně se znovu přeloží {} crates, bylo {}. Nově: \
                 {}. Oprava: novou závislost odeber, nebo ať crate dostane, co potřebuje, jako \
                 hodnotu, funkci nebo trait.",
                settled.len(),
                before.len(),
                new.join(", ")
            ));
            verdict.lines.insert(line(name, before));
        } else {
            verdict
                .lines
                .insert(line(name, if add { names } else { &settled }));
        }
    }
    verdict
}

fn line(name: &str, names: &BTreeSet<String>) -> String {
    let mut line = format!("{name} {}", names.len());
    for other in names {
        line.push(' ');
        line.push_str(other);
    }
    line
}

/// A crate that is new after a change of `name`, with the dependency that has brought it: a new one
/// on what was built again before, or one on another new crate.
fn came(
    other: &str,
    name: &str,
    before: &BTreeSet<String>,
    names: &BTreeSet<String>,
    dependencies: &Dependencies,
) -> String {
    let on = dependencies.get(other).copied().unwrap_or_default();
    let (old, new): (Vec<&String>, Vec<&String>) = on
        .iter()
        .filter(|to| *to != other && (*to == name || names.contains(*to)))
        .partition(|to| *to == name || before.contains(*to));
    let (how, through) = if old.is_empty() {
        ("přes", new)
    } else {
        ("nová závislost", old)
    };
    let edges: Vec<String> = through
        .iter()
        .map(|to| format!("{other} → {to}"))
        .collect();
    format!("{other} ({how} {})", edges.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    type Shape<'a> = &'a [(&'a str, &'a [&'a str])];

    /// The window of today in small: a part, the hub over it, a view and the application.
    const TODAY: Shape<'static> = &[
        ("fs", &[]),
        ("git", &["fs", "serde"]),
        ("search", &["fs"]),
        ("window", &["git", "search"]),
        ("git_view", &["git", "window"]),
        ("app", &["git_view", "window"]),
    ];

    fn owned(shape: Shape) -> Vec<(&str, Vec<String>)> {
        shape
            .iter()
            .map(|(name, on)| (*name, on.iter().map(ToString::to_string).collect()))
            .collect()
    }

    fn rebuilt_in(shape: Shape) -> Rebuilt {
        let owned = owned(shape);
        rebuilt(&owned.iter().map(|(name, on)| (*name, &on[..])).collect())
    }

    /// The verdict over `shape` with the file as it was written for `before`.
    fn judged(before: Shape, shape: Shape, add: bool) -> Verdict {
        let owned = owned(shape);
        let dependencies: Dependencies =
            owned.iter().map(|(name, on)| (*name, &on[..])).collect();
        judge(
            &rebuilt_in(before),
            &rebuilt(&dependencies),
            &dependencies,
            add,
        )
    }

    fn lines(verdict: &Verdict) -> Vec<&str> {
        verdict.lines.iter().map(String::as_str).collect()
    }

    const LINES_TODAY: [&str; 6] = [
        "app 0",
        "fs 5 app git git_view search window",
        "git 3 app git_view window",
        "git_view 1 app",
        "search 3 app git_view window",
        "window 2 app git_view",
    ];

    #[test]
    fn a_change_builds_again_all_that_stand_on_the_crate() {
        assert_eq!(lines(&anew(&rebuilt_in(TODAY))), LINES_TODAY);
    }

    #[test]
    fn the_file_is_read_as_it_is_written() {
        assert_eq!(parse(LINES_TODAY.into_iter()).unwrap(), rebuilt_in(TODAY));
        assert!(parse(["git 2 app"].into_iter()).is_err());
        assert!(parse(["git app"].into_iter()).is_err());
        assert!(parse(["git"].into_iter()).is_err());
    }

    #[test]
    fn what_holds_leaves_the_file_as_it_is() {
        let verdict = judged(TODAY, TODAY, false);
        assert!(verdict.worse.is_empty() && verdict.added.is_empty());
        assert_eq!(lines(&verdict), LINES_TODAY);
    }

    #[test]
    fn a_higher_number_fails_and_names_the_new_dependency() {
        let worse: Shape = &[
            ("fs", &[]),
            ("git", &["fs"]),
            ("search", &["fs", "git"]),
            ("window", &["git", "search"]),
            ("git_view", &["git", "window"]),
            ("app", &["git_view", "window"]),
        ];
        let verdict = judged(TODAY, worse, false);
        assert_eq!(
            verdict.worse,
            [
                "rebuild-count git: po jeho změně se znovu přeloží 4 crates, bylo 3. Nově: search \
                 (nová závislost search → git). Oprava: novou závislost odeber, nebo ať crate \
                 dostane, co potřebuje, jako hodnotu, funkci nebo trait."
            ]
        );
        // The line of what got worse stays, so the next run fails too.
        assert_eq!(lines(&verdict), LINES_TODAY);
    }

    #[test]
    fn a_crate_that_came_with_another_says_through_which() {
        let before: Shape = &[
            ("fs", &[]),
            ("git", &[]),
            ("window", &["git"]),
            ("app", &["window"]),
        ];
        let worse: Shape = &[
            ("fs", &[]),
            ("git", &["fs"]),
            ("window", &["git"]),
            ("app", &["window"]),
        ];
        let verdict = judged(before, worse, false);
        assert_eq!(verdict.worse.len(), 1);
        assert!(
            verdict.worse[0].contains(
                "rebuild-count fs: po jeho změně se znovu přeloží 3 crates, bylo 0. Nově: app \
                 (přes app → window), git (nová závislost git → fs), window (přes window → git)."
            ),
            "{}",
            verdict.worse[0]
        );
    }

    #[test]
    fn a_lower_number_is_written() {
        let better: Shape = &[
            ("fs", &[]),
            ("git", &["fs"]),
            ("search", &["fs"]),
            ("window", &["git", "search"]),
            ("git_view", &["git"]),
            ("app", &["git_view", "window"]),
        ];
        let verdict = judged(TODAY, better, false);
        assert!(verdict.worse.is_empty());
        assert_eq!(
            lines(&verdict),
            [
                "app 0",
                "fs 5 app git git_view search window",
                "git 3 app git_view window",
                "git_view 1 app",
                "search 2 app window",
                "window 1 app",
            ]
        );
    }

    const WITH_LSP: Shape<'static> = &[
        ("fs", &[]),
        ("git", &["fs"]),
        ("search", &["fs"]),
        ("lsp", &["search"]),
        ("window", &["git", "search"]),
        ("git_view", &["git", "window"]),
        ("app", &["git_view", "window", "lsp"]),
    ];

    #[test]
    fn a_new_crate_fails_until_it_is_added() {
        let verdict = judged(TODAY, WITH_LSP, false);
        assert_eq!(
            verdict.worse,
            [
                "rebuild-count lsp: crate nemá řádek v xtask/rebuilds.txt. Oprava: task \
                 checks:lint:structure:fix."
            ]
        );
        assert!(verdict.added.is_empty());
        assert_eq!(lines(&verdict), LINES_TODAY);
    }

    #[test]
    fn the_fix_adds_a_new_crate_to_what_it_stands_on() {
        let verdict = judged(TODAY, WITH_LSP, true);
        assert!(verdict.worse.is_empty());
        assert_eq!(
            verdict.added,
            [
                "rebuild-count lsp: nový crate má řádek v xtask/rebuilds.txt, po jeho změně se \
                 znovu přeloží 1 crates."
            ]
        );
        assert_eq!(
            lines(&verdict),
            [
                "app 0",
                "fs 6 app git git_view lsp search window",
                "git 3 app git_view window",
                "git_view 1 app",
                "lsp 1 app",
                "search 4 app git_view lsp window",
                "window 2 app git_view",
            ]
        );
    }

    #[test]
    fn a_new_crate_does_not_hide_what_it_brings() {
        let before: Shape =
            &[("fs", &[]), ("git", &[]), ("git_view", &["git"])];
        let worse: Shape = &[
            ("fs", &[]),
            ("git", &[]),
            ("lsp", &["fs"]),
            ("git_view", &["git", "lsp"]),
        ];
        let verdict = judged(before, worse, true);
        assert_eq!(verdict.worse.len(), 1);
        assert!(
            verdict.worse[0].contains(
                "rebuild-count fs: po jeho změně se znovu přeloží 1 crates, bylo 0. Nově: \
                 git_view (přes git_view → lsp)."
            ),
            "{}",
            verdict.worse[0]
        );
        assert_eq!(
            lines(&verdict),
            ["fs 0", "git 1 git_view", "git_view 0", "lsp 1 git_view"]
        );
    }

    #[test]
    fn a_removed_crate_loses_its_line() {
        let without: Shape = &[
            ("fs", &[]),
            ("git", &["fs"]),
            ("window", &["git"]),
            ("git_view", &["git", "window"]),
            ("app", &["git_view", "window"]),
        ];
        let verdict = judged(TODAY, without, false);
        assert!(verdict.worse.is_empty() && verdict.added.is_empty());
        assert_eq!(
            lines(&verdict),
            [
                "app 0",
                "fs 4 app git git_view window",
                "git 3 app git_view window",
                "git_view 1 app",
                "window 2 app git_view",
            ]
        );
    }
}
