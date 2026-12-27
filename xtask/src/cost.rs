//! Which split would save build time.
//!
//! Joins how long each crate compiles (cargo's timing report), what changes (git) and what each
//! module uses. The savings replay the commits of the past on the split crate. They rank splits
//! and do not promise seconds: the time of a crate is divided among its modules by their lines,
//! and the report is of a build from nothing, as in CI. An incremental build takes a part of it.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
    process::Command,
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

use crate::{
    graph::{cycles, reached},
    modules::Modules,
    workspace::{Crate, Workspace},
};

/// How many rows a table has.
const TOP: usize = 15;
/// A commit with more files is a move or a reformatting, and says nothing of what changes.
const MAX_FILES: usize = 60;
/// Minutes below which a split is not worth a row.
const WORTH: f64 = 0.05;

pub(crate) struct Options {
    timings: String,
    only: Option<String>,
    since: String,
}

impl Options {
    pub(crate) fn parse(args: &[String]) -> Result<Self> {
        let (mut timings, mut only, mut since) =
            (None, None, "12 months ago".to_string());
        let mut args = args.iter();
        while let Some(flag) = args.next() {
            let value = args
                .next()
                .with_context(|| format!("{flag} needs a value"))?
                .clone();
            match flag.as_str() {
                "--timings" => timings = Some(value),
                "--crate" => only = Some(value).filter(|name| !name.is_empty()),
                "--since" => since = value,
                _ => bail!("{flag}?"),
            }
        }
        Ok(Self {
            timings: timings.context("--timings is needed")?,
            only,
            since,
        })
    }
}

/// Seconds until the crates that use a crate can start, and until it is done.
#[derive(Clone, Copy)]
struct Time {
    front: f64,
    total: f64,
}

struct Timings {
    crates: BTreeMap<String, Time>,
    link: f64,
}

impl Timings {
    fn read(path: &str) -> Result<Self> {
        let text = std::fs::read_to_string(path).context(path.to_string())?;
        let units = text
            .split_once("const UNIT_DATA = ")
            .and_then(|(_, rest)| rest.split_once("];"))
            .with_context(|| {
                format!("{path}: cargo has changed its timing report")
            })?;
        let units: Vec<Value> = serde_json::from_str(&format!("{}]", units.0))?;
        let mut found = Self {
            crates: BTreeMap::new(),
            link: 0.0,
        };
        for unit in &units {
            let name = unit["name"].as_str().context("a unit's name")?;
            let total = unit["duration"].as_f64().context("a unit's duration")?;
            match unit["target"].as_str().unwrap_or_default().trim() {
                "" => {
                    let front =
                        unit["sections"][0][1]["end"].as_f64().unwrap_or(total);
                    found.crates.insert(name.to_string(), Time { front, total });
                }
                target if name == "lapce" && target.ends_with("\"bin\"") => {
                    found.link = total
                }
                _ => {}
            }
        }
        Ok(found)
    }

    fn of(&self, name: &str) -> Time {
        self.crates.get(name).copied().unwrap_or(Time {
            front: 0.0,
            total: 0.0,
        })
    }

    /// Seconds from a change in `name` to a linked binary, with a free core for every crate.
    fn wait(&self, workspace: &Workspace, name: &str) -> f64 {
        fn start<'a>(
            timings: &Timings,
            again: &BTreeMap<&'a str, &'a Crate>,
            name: &'a str,
            known: &mut HashMap<&'a str, f64>,
        ) -> f64 {
            if let Some(at) = known.get(name) {
                return *at;
            }
            let mut at: f64 = 0.0;
            for dep in &again[name].deps {
                if again.contains_key(dep.as_str()) {
                    at = at.max(
                        start(timings, again, dep, known) + timings.of(dep).front,
                    );
                }
            }
            known.insert(name, at);
            at
        }
        let again: BTreeMap<&str, &Crate> = workspace
            .dependents(name)
            .into_iter()
            .map(|c| (c.name.as_str(), c))
            .collect();
        let mut known = HashMap::new();
        let ends = again
            .keys()
            .map(|name| start(self, &again, name, &mut known) + self.of(name).total)
            .fold(0.0, f64::max);
        ends + self.link
    }
}

/// The files of each commit under the names they have today, and how many commits were too large.
fn commits(since: &str) -> Result<(Vec<Vec<String>>, usize)> {
    let output = Command::new("git")
        .args([
            "-c",
            "diff.renameLimit=0",
            "-c",
            "core.quotePath=false",
            "log",
            "--no-merges",
        ])
        .args([
            "--name-status",
            "-M",
            "--format=@%h",
            &format!("--since={since}"),
        ])
        .output()
        .context("git log")?;
    ensure!(
        output.status.success(),
        "git log: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let log = String::from_utf8(output.stdout)?;
    let mut today: HashMap<String, String> = HashMap::new();
    let (mut found, mut large) = (Vec::new(), 0);
    for commit in log.split("\n@") {
        let mut files = Vec::new();
        let mut renames = Vec::new();
        for row in commit.lines().skip(1).filter(|row| !row.is_empty()) {
            let mut cells = row.split('\t');
            let (Some(status), Some(from)) = (cells.next(), cells.next()) else {
                continue;
            };
            let path = cells.next().unwrap_or(from);
            let now = today.get(path).cloned().unwrap_or_else(|| path.to_string());
            if status.starts_with('R') {
                renames.push((from.to_string(), now.clone()));
            }
            files.push(now);
        }
        // Only now: the log goes back in time, and the commit's own files have their new names.
        today.extend(renames);
        if files.len() > MAX_FILES {
            large += 1;
        } else {
            found.push(files);
        }
    }
    Ok((found, large))
}

/// The modules of one crate and the commits that touched it.
struct Split<'a> {
    modules: Modules<'a>,
    /// The modules each commit touched; an empty name stands for the crate's other files.
    commits: Vec<BTreeSet<String>>,
    /// Seconds the crate compiles.
    time: f64,
    lines: usize,
}

impl<'a> Split<'a> {
    fn new(of: &'a Crate, commits: &[Vec<String>], time: f64) -> Self {
        let modules = Modules::of(of);
        let by_file: BTreeMap<&Path, &String> = modules
            .files
            .iter()
            .map(|(name, source)| (source.path.as_path(), name))
            .collect();
        let commits = commits
            .iter()
            .map(|files| {
                files
                    .iter()
                    .filter(|file| is_in(of, file))
                    .map(|file| {
                        by_file
                            .get(Path::new(file))
                            .map_or("", |name| name)
                            .to_string()
                    })
                    .collect::<BTreeSet<_>>()
            })
            .filter(|touched| !touched.is_empty())
            .collect();
        let lines = modules.files.values().map(|source| source.lines).sum();
        Self {
            modules,
            commits,
            time,
            lines,
        }
    }

    fn lines(&self, names: &BTreeSet<&String>) -> usize {
        names
            .iter()
            .map(|name| self.modules.files[*name].lines)
            .sum()
    }

    /// Minutes saved had `names` been a crate that uses the rest: a change in it alone spares
    /// the rest.
    fn saved_above(&self, names: &BTreeSet<&String>) -> f64 {
        let part = self.lines(names) as f64 / self.lines as f64;
        let alone = self
            .commits
            .iter()
            .filter(|touched| touched.iter().all(|n| names.contains(n)));
        alone.count() as f64 * self.time * (1.0 - part) / 60.0
    }

    /// Minutes saved had `names` been a crate the rest uses: a change of the rest alone spares
    /// it.
    fn saved_below(&self, names: &BTreeSet<&String>) -> f64 {
        let part = self.lines(names) as f64 / self.lines as f64;
        let without = self
            .commits
            .iter()
            .filter(|touched| !touched.iter().any(|n| names.contains(n)));
        without.count() as f64 * self.time * part / 60.0
    }

    /// What can be a crate as it is: a module with all that uses it, or with all it uses.
    fn ready(&self) -> Vec<(f64, &'static str, BTreeSet<&String>)> {
        let mut found: Vec<(f64, &'static str, BTreeSet<&String>)> = Vec::new();
        for name in self.modules.files.keys() {
            let above =
                reached(name, |at| self.modules.users(at).map(|(user, _)| user));
            found.push((self.saved_above(&above), "nad", above));
            let below = reached(name, |at| self.modules.uses[at].keys());
            found.push((self.saved_below(&below), "pod", below));
        }
        found.retain(|(saved, _, names)| {
            *saved >= WORTH && names.len() < self.modules.files.len()
        });
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        // Of groups that differ in a few modules the best stands for all.
        let mut kept: Vec<(f64, &'static str, BTreeSet<&String>)> = Vec::new();
        for (saved, place, names) in found {
            let is_new = kept.iter().all(|(_, other, known)| {
                let common: BTreeSet<_> =
                    known.intersection(&names).copied().collect();
                *other != place
                    || (self.lines(&common) as f64)
                        < 0.8 * self.lines(known).max(self.lines(&names)) as f64
            });
            if is_new {
                kept.push((saved, place, names));
            }
        }
        kept
    }
}

fn is_in(of: &Crate, file: &str) -> bool {
    let inside = Path::new(file).strip_prefix(&of.dir);
    inside.is_ok_and(|inside| !inside.starts_with("tests"))
}

pub(crate) fn report(workspace: &Workspace, options: &Options) -> Result<bool> {
    let timings = Timings::read(&options.timings)?;
    let (commits, large) = commits(&options.since)?;
    println!(
        "Historie od „{}“: {} commitů ({large} s více než {MAX_FILES} soubory se nepočítá).\n\
         Časy jsou z překladu od nuly jako v CI, lokálně je díky inkrementálnímu překladu čekání \
         zhruba poloviční až třetinové.\n",
        options.since,
        commits.len()
    );

    let mut ranked: Vec<(&Crate, usize, f64)> = workspace
        .crates
        .values()
        .map(|of| {
            let changes = commits
                .iter()
                .filter(|files| files.iter().any(|f| is_in(of, f)));
            (of, changes.count(), timings.wait(workspace, &of.name))
        })
        .collect();
    ranked.sort_by(|a, b| (b.1 as f64 * b.2).total_cmp(&(a.1 as f64 * a.2)));
    println!("CRATES podle ceny (změny × čekání na překlad po změně)\n");
    table(
        &[
            "crate",
            "řádků",
            "změn",
            "překlad s",
            "přeloží se crates",
            "čekání s",
            "cena min",
        ],
        &[0],
        ranked.iter().take(TOP).map(|(of, changes, wait)| {
            vec![
                of.name.clone(),
                of.lines().to_string(),
                changes.to_string(),
                number(timings.of(&of.name).total),
                workspace.dependents(&of.name).len().to_string(),
                number(*wait),
                number(wait * *changes as f64 / 60.0),
            ]
        }),
    );

    let own = |(of, changes, _): &&(&Crate, usize, f64)| {
        timings.of(&of.name).total * *changes as f64
    };
    let of = match &options.only {
        Some(name) => workspace
            .crates
            .get(name)
            .with_context(|| format!("no crate {name}"))?,
        None => {
            ranked
                .iter()
                .max_by(|a, b| own(a).total_cmp(&own(b)))
                .context("no crate")?
                .0
        }
    };
    let split = Split::new(of, &commits, timings.of(&of.name).total);
    println!(
        "\n\n{}: {} modulů, {} změn, sám se překládá {} s (celkem {} min)\n",
        of.name,
        split.modules.files.len(),
        split.commits.len(),
        number(split.time),
        number(split.commits.len() as f64 * split.time / 60.0)
    );

    println!("JDE VYČLENIT HNED (celá skupina najednou, žádná vazba se neruší)\n");
    let ready = split.ready();
    if ready.is_empty() {
        println!("nic, co by něco ušetřilo");
    } else {
        table(
            &["úspora min", "řádků", "kam", "moduly"],
            &[2, 3],
            ready.iter().take(TOP).map(|(saved, place, names)| {
                let mut shown: Vec<_> =
                    names.iter().map(|name| name.as_str()).collect();
                shown.sort_by_key(|name| {
                    std::cmp::Reverse(split.modules.files[*name].lines)
                });
                vec![
                    number(*saved),
                    split.lines(names).to_string(),
                    place.to_string(),
                    first(&shown, 5),
                ]
            }),
        );
    }

    println!("\n\nKRUHY (moduly, které se navzájem potřebují a drží pohromadě)\n");
    let found = cycles(&split.modules.uses);
    if found.is_empty() {
        println!("žádné");
    }
    for group in &found {
        let names: Vec<_> = group.iter().map(|name| name.as_str()).collect();
        println!(
            "{} modulů, {} řádků: {}",
            group.len(),
            split.lines(group),
            names.join(", ")
        );
    }

    println!(
        "\n\nPO PŘERUŠENÍ VAZEB (modul sám v crate nad; kdo ho používá, na něj nesmí sahat přímo)\n"
    );
    let mut alone: Vec<_> = split
        .modules
        .files
        .keys()
        .map(|name| (split.saved_above(&BTreeSet::from([name])), name))
        .filter(|(saved, name)| {
            *saved >= WORTH && split.modules.users(name).next().is_some()
        })
        .collect();
    alone.sort_by(|a, b| b.0.total_cmp(&a.0));
    table(
        &[
            "modul",
            "řádků",
            "změn",
            "úspora min",
            "vazeb",
            "kdo ho používá",
        ],
        &[0, 5],
        alone.iter().take(TOP).map(|(saved, name)| {
            let mut users: Vec<_> = split.modules.users(name).collect();
            users.sort_by_key(|(_, times)| std::cmp::Reverse(*times));
            let shown: Vec<_> = users
                .iter()
                .map(|(user, times)| format!("{user} {times}×"))
                .collect();
            vec![
                name.to_string(),
                split.modules.files[*name].lines.to_string(),
                split
                    .commits
                    .iter()
                    .filter(|touched| touched.contains(*name))
                    .count()
                    .to_string(),
                number(*saved),
                users
                    .iter()
                    .map(|(_, times)| times)
                    .sum::<usize>()
                    .to_string(),
                first(&shown.iter().map(String::as_str).collect::<Vec<_>>(), 4),
            ]
        }),
    );
    Ok(true)
}

fn number(value: f64) -> String {
    format!("{value:.1}").replace('.', ",")
}

fn first(names: &[&str], count: usize) -> String {
    let more = names.len().saturating_sub(count);
    let shown = names[..names.len() - more].join(", ");
    if more > 0 {
        format!("{shown} a {more} dalších")
    } else {
        shown
    }
}

/// Prints `rows` in columns, those in `left` aligned to the left.
fn table(head: &[&str], left: &[usize], rows: impl Iterator<Item = Vec<String>>) {
    let head = head.iter().map(ToString::to_string).collect();
    let rows: Vec<Vec<String>> = std::iter::once(head).chain(rows).collect();
    let widths: Vec<usize> = (0..rows[0].len())
        .map(|at| {
            rows.iter()
                .map(|row| row[at].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    for (at, row) in rows.iter().enumerate() {
        let cells: Vec<String> = row
            .iter()
            .enumerate()
            .map(|(at, cell)| {
                let width = widths[at];
                if left.contains(&at) {
                    format!("{cell:<width$}")
                } else {
                    format!("{cell:>width$}")
                }
            })
            .collect();
        println!("{}", cells.join("  ").trim_end());
        if at == 0 {
            println!(
                "{}",
                widths
                    .iter()
                    .map(|width| "-".repeat(*width))
                    .collect::<Vec<_>>()
                    .join("  ")
            );
        }
    }
}
