//! The rules a machine can decide.
//!
//! - `unused-export`: a library's `pub` is for what another crate names. `--fix` makes the rest
//!   `pub(crate)`, and the compiler then finds what nothing uses at all.
//! - `module-cycle`: modules that need each other cannot be split into crates.
//! - `button-tooltip`: a button says what it does when the pointer rests on it, see [`buttons`].
//! - `other-system`: Aigent is for macOS, a branch for one system is what it cannot be built or
//!   tested without, see [`systems`].
//! - `crate-direction`: a part of the application knows nothing of the window, see [`direction`].
//! - `crate-name`: a crate is called by why it exists.
//! - `rebuild-count`: a change of a crate builds again no more crates than before, see [`rebuilds`].
//!
//! What was there before a rule is in `xtask/baseline.txt`. A rule fails on anything new, and a line
//! that no longer holds is removed, so the list only gets shorter. `--bless` writes the baseline anew.
//!
//! How many crates build again after a change of each is in `xtask/rebuilds.txt`, kept the same way: a
//! higher number fails, a lower one is written, `--fix` gives a new crate its line and `--bless` writes
//! all of them anew.

use std::{
    collections::BTreeSet,
    fmt::Write as _,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

use crate::{
    buttons, direction,
    exports::{self, Export},
    graph,
    modules::Modules,
    rebuilds,
    source::Source,
    systems,
    workspace::Workspace,
};

const BASELINE: &str = "xtask/baseline.txt";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Check,
    Fix,
    FixAll,
    Bless,
}

struct Finding {
    /// The line in the baseline: the rule and what is wrong, without a line number.
    key: String,
    /// Where it is and how to mend it.
    message: String,
}

/// Whether there is nothing new. `fix` mends what it can of the new, with `all` of the known too.
pub(crate) fn run(workspace: &Workspace, mode: Mode) -> Result<bool> {
    let rebuilds_hold = rebuild_counts(workspace, mode)?;
    let baseline = List::read(&workspace.root, BASELINE)?;
    let known: BTreeSet<&str> = baseline.keys().collect();
    let mut findings = Vec::new();
    for of in workspace.crates.values() {
        let mut unused = exports::unused(workspace, of);
        if mode == Mode::Fix || mode == Mode::FixAll {
            let is_known = |export: &Export| {
                known.contains(unused_export(&of.name, export).key.as_str())
            };
            unused.retain(|export| mode == Mode::FixAll || !is_known(export));
            make_private(workspace, &unused)?;
        } else {
            findings
                .extend(unused.iter().map(|export| unused_export(&of.name, export)));
        }
        findings.extend(module_cycles(&of.name, &Modules::of(of)));
        findings.extend(of.library.iter().flat_map(bare_buttons));
        findings.extend(of.library.iter().flat_map(system_branches));
    }
    findings.extend(direction::faults(workspace).into_iter().map(|fault| {
        let key = format!("{} {}", fault.rule, fault.what);
        let message = format!("{key}: {}.", fault.how);
        Finding { key, message }
    }));
    if mode == Mode::Fix || mode == Mode::FixAll {
        return Ok(true);
    }
    if mode == Mode::Bless {
        let keys: BTreeSet<&str> = findings
            .iter()
            .map(|finding| finding.key.as_str())
            .collect();
        baseline.write(&keys)?;
        println!("{BASELINE}: {} nálezů", keys.len());
        return Ok(true);
    }
    let (new, gone) = compare(&findings, &known);
    for finding in &new {
        println!("{}\n", finding.message);
    }
    if !gone.is_empty() {
        let left: BTreeSet<&str> =
            baseline.keys().filter(|key| !gone.contains(key)).collect();
        baseline.write(&left)?;
        println!(
            "{BASELINE}: {} vyřešených řádků smazáno, zbývá {}",
            gone.len(),
            left.len()
        );
    }
    if !new.is_empty() {
        println!("{} nových nálezů", new.len());
    }
    Ok(new.is_empty() && rebuilds_hold)
}

/// Whether a change of no crate builds again more than `xtask/rebuilds.txt` says. The file follows
/// what got better, and with a fix what is new.
fn rebuild_counts(workspace: &Workspace, mode: Mode) -> Result<bool> {
    let list = List::read(&workspace.root, rebuilds::FILE)?;
    let crates = workspace.crates.values();
    let dependencies = crates
        .map(|of| (of.name.as_str(), of.deps.as_slice()))
        .collect();
    let now = rebuilds::rebuilt(&dependencies);
    let verdict = if mode == Mode::Bless {
        rebuilds::anew(&now)
    } else {
        let known = rebuilds::parse(list.keys()).context(rebuilds::FILE)?;
        rebuilds::judge(&known, &now, &dependencies, mode != Mode::Check)
    };
    for message in &verdict.added {
        println!("{message}\n");
    }
    // A fix says nothing of what it cannot mend, as with the other rules: the check does.
    let worse = if mode == Mode::Check {
        verdict.worse.as_slice()
    } else {
        &[]
    };
    for message in worse {
        println!("{message}\n");
    }
    let lines: BTreeSet<&str> = verdict.lines.iter().map(String::as_str).collect();
    if !list.keys().eq(lines.iter().copied()) {
        list.write(&lines)?;
        println!("{}: přepsáno, {} řádků", rebuilds::FILE, lines.len());
    }
    Ok(worse.is_empty())
}

/// A file of known findings, one in a line, below a comment that says what it is.
struct List {
    name: &'static str,
    path: PathBuf,
    text: String,
}

impl List {
    fn read(root: &Path, name: &'static str) -> Result<Self> {
        let path = root.join(name);
        let text = std::fs::read_to_string(&path).context(name)?;
        Ok(Self { name, path, text })
    }

    fn keys(&self) -> impl Iterator<Item = &str> {
        self.text
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
    }

    fn write(&self, keys: &BTreeSet<&str>) -> Result<()> {
        let mut text = String::new();
        for line in self.text.lines().filter(|line| line.starts_with('#')) {
            writeln!(text, "{line}")?;
        }
        for key in keys {
            writeln!(text, "{key}")?;
        }
        std::fs::write(&self.path, text).context(self.name)
    }
}

fn compare<'a>(
    findings: &'a [Finding],
    known: &BTreeSet<&'a str>,
) -> (Vec<&'a Finding>, Vec<&'a str>) {
    let new = findings
        .iter()
        .filter(|finding| !known.contains(finding.key.as_str()))
        .collect();
    let found: BTreeSet<&str> = findings
        .iter()
        .map(|finding| finding.key.as_str())
        .collect();
    (new, known.difference(&found).copied().collect())
}

fn unused_export(of: &str, export: &Export) -> Finding {
    let name = &export.name;
    let at = export.at.start();
    Finding {
        key: format!("unused-export {of} {name}"),
        message: format!(
            "{}:{}:{}: unused-export: „{name}“ žádný jiný crate nečte. Oprava: pub(crate), \
             nebo task checks:lint:structure:fix.",
            export.source.path.display(),
            at.line,
            at.column + 1
        ),
    }
}

fn bare_buttons(source: &Source) -> Vec<Finding> {
    let path = source.path.display();
    let found = buttons::without_tooltip(source).into_iter();
    found
        .map(|bare| {
            let at = bare.at.start();
            Finding {
                key: format!("button-tooltip {path} {} {}", bare.function, bare.number),
                message: format!(
                    "{path}:{}:{}: button-tooltip: tlačítko ve funkci „{}“ nemá tooltip. \
                     Oprava: připoj .tooltip(\"What it does\").",
                    at.line,
                    at.column + 1,
                    bare.function
                ),
            }
        })
        .collect()
}

fn system_branches(source: &Source) -> Vec<Finding> {
    let path = source.path.display();
    let found = systems::branches(source).into_iter();
    found
        .map(|branch| {
            let at = branch.at.start();
            let (within, number) = (&branch.within, branch.number);
            Finding {
                key: format!("other-system {path} {within} {number}"),
                message: format!(
                    "{path}:{}:{}: other-system: „{within}“ se větví podle systému. Aigent je pro \
                     macOS. Oprava: nech jen chování macOS, i pro testy na Linuxu.",
                    at.line,
                    at.column + 1,
                ),
            }
        })
        .collect()
}

/// One finding for each module in a cycle: a cycle that grows names what has joined it.
fn module_cycles(of: &str, modules: &Modules) -> Vec<Finding> {
    let mut findings = Vec::new();
    for group in graph::cycles(&modules.uses) {
        for name in &group {
            let others = modules.uses[*name]
                .keys()
                .filter(|other| group.contains(other));
            findings.push(Finding {
                key: format!("module-cycle {of} {name}"),
                message: format!(
                    "{}: module-cycle: modul „{name}“ je v kruhu s {}. Oprava: společnou část \
                     přesuň do modulu, na kterém závisí oba.",
                    modules.files[*name].path.display(),
                    others.map(String::as_str).collect::<Vec<_>>().join(", ")
                ),
            });
        }
    }
    findings
}

/// A change of a file: what is there from a place on, and what comes instead.
struct Edit {
    line: usize,
    column: usize,
    length: usize,
    text: String,
}

/// What makes an export private to its crate.
fn edits(export: &Export) -> Vec<Edit> {
    let (start, end) = (export.at.start(), export.at.end());
    let edit = |length, text: &str| Edit {
        line: start.line,
        column: start.column,
        length,
        text: text.to_string(),
    };
    match &export.alone {
        None => vec![edit("pub".len(), "pub(crate)")],
        Some((use_end, alone)) => {
            let at = use_end.end();
            let after = Edit {
                line: at.line,
                column: at.column,
                length: 0,
                text: alone.clone(),
            };
            vec![edit(end.column - start.column, ""), after]
        }
    }
}

fn make_private(workspace: &Workspace, unused: &[Export]) -> Result<()> {
    let files: BTreeSet<_> =
        unused.iter().map(|export| &export.source.path).collect();
    for file in files {
        let path = workspace.root.join(file);
        let text = std::fs::read_to_string(&path)?;
        let of_file: Vec<_> =
            unused.iter().filter(|e| e.source.path == *file).collect();
        std::fs::write(
            &path,
            edited(&text, of_file.iter().flat_map(|e| edits(e)).collect())?,
        )?;
        println!("{}: {}× pub(crate)", file.display(), of_file.len());
    }
    Ok(())
}

fn edited(text: &str, mut edits: Vec<Edit>) -> Result<String> {
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    // From the end, so that an edit moves no place that is still to come.
    edits.sort_by_key(|edit| std::cmp::Reverse((edit.line, edit.column)));
    for edit in edits {
        let line = &mut lines[edit.line - 1];
        let byte = |column: usize| {
            line.char_indices()
                .map(|(at, _)| at)
                .chain([line.len()])
                .nth(column)
        };
        let start = byte(edit.column).context("a place in the line")?;
        let mut end =
            byte(edit.column + edit.length).context("a place in the line")?;
        // With one of a group goes its comma.
        if edit.text.is_empty() && line[end..].starts_with(',') {
            end += 1;
        }
        line.replace_range(start..end, &edit.text);
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::{source::Source, workspace::Crate};

    fn workspace(shape: &str, user: &str) -> Workspace {
        let make = |name: &str, deps: &[&str], text: &str| {
            let path = PathBuf::from(format!("crates/{name}/src/{name}.rs"));
            let made = Crate {
                name: name.into(),
                dir: format!("crates/{name}").into(),
                root: path.clone(),
                deps: deps.iter().map(ToString::to_string).collect(),
                library: vec![Source::parse(path, text).unwrap()],
                others: Vec::new(),
            };
            (name.to_string(), made)
        };
        Workspace {
            root: PathBuf::new(),
            crates: [make("shape", &[], shape), make("user", &["shape"], user)]
                .into(),
        }
    }

    fn unused_in(shape: &str, user: &str) -> Vec<String> {
        let workspace = workspace(shape, user);
        exports::unused(&workspace, &workspace.crates["shape"])
            .iter()
            .map(|export| export.name.clone())
            .collect()
    }

    #[test]
    fn an_export_no_other_crate_names_is_unused() {
        let shape = "pub fn read() {} pub fn own() {} fn private() { own() }
            pub struct S; impl S { pub fn seen(&self) {} pub fn alone(&self) {} }";
        assert_eq!(
            unused_in(shape, "fn f(s: shape::S) { shape::read(); s.seen() }"),
            ["own", "alone"]
        );
    }

    #[test]
    fn what_a_used_export_shows_is_used() {
        let shape = "pub struct Shown(Deeper); pub struct Deeper; pub struct Hidden;
            pub fn read() -> Shown { let _ = Hidden; todo!() }";
        assert_eq!(unused_in(shape, "use shape::read;"), ["Hidden"]);
    }

    #[test]
    fn a_test_and_an_example_read_exports() {
        let shape = "/// ```\n/// shape::shown()\n/// ```\npub fn shown() {}\npub fn tested() {}";
        assert!(
            unused_in(shape, "#[cfg(test)] mod t { fn f() { shape::tested() } }")
                .is_empty()
        );
    }

    #[test]
    fn a_reexport_is_an_export() {
        let shape =
            "mod a { pub struct X; pub struct Y; } pub use a::X; pub use a::Y as Z;";
        assert_eq!(unused_in(shape, "use shape::Z;"), ["X", "X"]);
    }

    #[test]
    fn the_fix_takes_an_unused_name_out_of_its_group() {
        let shape = "pub use a::{X, b::Y, Z};\npub fn own() {}";
        let workspace = workspace(shape, "use shape::Z;");
        let unused = exports::unused(&workspace, &workspace.crates["shape"]);
        let text = edited(shape, unused.iter().flat_map(edits).collect()).unwrap();
        let words =
            |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(
            words(&text),
            "pub use a::{ Z}; pub(crate) use a::b::Y; pub(crate) use a::X; pub(crate) fn own() {}"
        );
    }

    /// How many groups the exports of `shape` make, read by these crates.
    fn groups_of(shape: &str, readers: &[(&str, &str)]) -> usize {
        let mut workspace = workspace(shape, "");
        workspace.crates.remove("user");
        for (name, text) in readers {
            let mut reader =
                self::workspace("", text).crates.remove("user").unwrap();
            reader.name = name.to_string();
            workspace.crates.insert(name.to_string(), reader);
        }
        exports::groups(&workspace, &workspace.crates["shape"]).len()
    }

    #[test]
    fn exports_with_other_readers_are_groups_unless_one_uses_the_other() {
        let readers = [("one", "use shape::a;"), ("two", "use shape::b;")];
        assert_eq!(groups_of("pub fn a() {} pub fn b() {}", &readers), 2);
        assert_eq!(
            groups_of("pub fn a() { c() } pub fn b() { c() } fn c() {}", &readers),
            1
        );
    }

    #[test]
    fn a_reader_joins_what_it_reads_unless_it_puts_the_application_together() {
        let shape = "pub fn a() {} pub fn b() {}";
        assert_eq!(groups_of(shape, &[("one", "use shape::{a, b};")]), 1);
        assert_eq!(groups_of(shape, &[("workbench", "use shape::{a, b};")]), 2);
    }

    #[test]
    fn the_baseline_only_gets_shorter() {
        let findings = ["kept", "new"].map(|key| Finding {
            key: key.into(),
            message: key.into(),
        });
        let (new, gone) = compare(&findings, &BTreeSet::from(["kept", "mended"]));
        assert_eq!(
            new.iter()
                .map(|finding| finding.key.as_str())
                .collect::<Vec<_>>(),
            ["new"]
        );
        assert_eq!(gone, ["mended"]);
    }

    #[test]
    fn a_list_keeps_what_it_says_of_itself() {
        let dir = std::env::temp_dir().join(format!("xtask-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("list"), "# What it is.\n# More.\nb\na\n").unwrap();
        let list = List::read(&dir, "list").unwrap();
        assert_eq!(list.keys().collect::<Vec<_>>(), ["b", "a"]);
        list.write(&BTreeSet::from(["b"])).unwrap();
        let text = std::fs::read_to_string(dir.join("list")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(text, "# What it is.\n# More.\nb\n");
    }
}
