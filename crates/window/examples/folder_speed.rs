//! How fast the parts of the window work over a folder and what they hold up: a key in a terminal, also
//! while a large file is saved, the state of git after a write, the list of files, a search, and what the
//! process takes at rest. All of it is a copy in a temporary folder.
//!
//! `cargo run --profile fastdev -p window --example folder_speed [-- repository] [--limits .config/speed.toml]`

#[path = "support/limits.rs"]
mod limits;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use db::Database;
use document::Saved;
use process::Environment;
use terminal::{Output, Program, Programs, Size, Start};
use window::{LocalParts, Parts};

use limits::{Limits, ms};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// Nothing here takes longer unless it never comes.
const LIMIT: Duration = Duration::from_secs(20);

const KEYS: usize = 300;

/// The largest file that is opened is 16 MB.
const LARGE: usize = 15 * 1024 * 1024;

const FOLDERS: usize = 5;

/// The next message, looked for often enough for times under a millisecond.
fn next<T>(mut take: impl FnMut() -> Option<T>) -> Result<T> {
    let started = Instant::now();
    while started.elapsed() < LIMIT {
        if let Some(message) = take() {
            return Ok(message);
        }
        thread::sleep(Duration::from_micros(20));
    }
    Err("nothing has come".into())
}

/// From a key to its echo, which the system writes by itself.
fn keys(parts: &Parts, cwd: &Path) -> Result<Vec<Duration>> {
    let shells = parts.shells.as_ref().ok_or("no terminals")?;
    let opened = shells.open(&Start {
        cwd: cwd.to_path_buf(),
        folder: cwd.to_path_buf(),
        task: None,
        shell: None,
        does_cursor_blink: false,
        size: Size {
            columns: 80,
            lines: 24,
            ..Size::default()
        },
    })?;
    let mut times = Vec::with_capacity(KEYS);
    for _ in 0..KEYS {
        let started = Instant::now();
        opened.process.write(b"a".to_vec());
        loop {
            match next(|| opened.output.try_recv().ok())? {
                Output::Bytes(bytes) => {
                    opened.process.took(bytes.len());
                    if bytes.contains(&b'a') {
                        break;
                    }
                }
                end => return Err(format!("the terminal has ended: {end:?}").into()),
            }
        }
        times.push(started.elapsed());
        thread::sleep(Duration::from_millis(3));
    }
    Ok(times)
}

/// The same while a large file is saved again and again.
fn keys_with_saves(parts: &Parts, cwd: &Path, limits: &mut Limits) -> Result<()> {
    fs::write(cwd.join("large.txt"), "a line of text\n".repeat(LARGE / 15))?;
    let documents = parts.documents.as_ref().ok_or("no documents")?;
    let opened = documents.open(cwd, "large.txt")?;
    let is_over = AtomicBool::new(false);
    let (times, saves) = thread::scope(|scope| {
        let is_over = &is_over;
        let saving = scope.spawn(move || {
            let mut saves = Vec::new();
            while !is_over.load(Ordering::Relaxed) {
                let started = Instant::now();
                let answer = opened.copy.save(opened.revision);
                let answer = answer.map_err(|it| format!("{it:?}"))?;
                match answer().map_err(|it| format!("{it:?}"))? {
                    Saved::Written(_) => saves.push(started.elapsed()),
                    other => return Err(format!("the save has ended by {other:?}")),
                }
            }
            Ok(saves)
        });
        let times = keys(parts, cwd);
        is_over.store(true, Ordering::Relaxed);
        (times, saving.join())
    });
    let saves = saves.map_err(|_| "the thread of the saves has panicked")??;
    limits.say("key_during_saves", "a key during saves", times?);
    limits.say("save", "a save of 15 MB", saves);
    Ok(())
}

fn git(parts: &Parts, cwd: &Path, limits: &mut Limits) -> Result<()> {
    let repositories = parts.repositories.as_ref().ok_or("no git")?;
    let started = Instant::now();
    repositories.status(cwd)?;
    println!("the first state of git: {}", ms(started.elapsed()));
    let mut times = Vec::new();
    for number in 0..10 {
        let name = format!("written_{number}.txt");
        fs::write(cwd.join(&name), "text")?;
        let started = Instant::now();
        while !repositories
            .status(cwd)?
            .changes
            .iter()
            .any(|it| it.path == name)
        {
            if started.elapsed() > LIMIT {
                return Err("git does not know of the file".into());
            }
            thread::sleep(Duration::from_millis(1));
        }
        times.push(started.elapsed());
    }
    limits.say("git_new_file", "git knows of a new file", times);
    Ok(())
}

fn search(parts: &Parts, cwd: &Path, limits: &mut Limits) -> Result<()> {
    // As in the default settings: the folder of git is the first by name and has most of the files.
    let left_out = [".git".to_string()];
    let searcher = parts.searcher.as_ref().ok_or("no search")?;
    let mut lists = Vec::new();
    let mut count = 0;
    for _ in 0..20 {
        let started = Instant::now();
        count = searcher.paths(cwd, &left_out)?.items.len();
        lists.push(started.elapsed());
    }
    limits.say("files", &format!("the list of {count} files"), lists);

    let mut found = searcher.found();
    let (mut firsts, mut ends) = (Vec::new(), Vec::new());
    for _ in 0..20 {
        let query = search::Query {
            text: "struct".to_string(),
            ..search::Query::default()
        };
        let id = search::Id::next();
        let started = Instant::now();
        searcher.start(cwd, &query, &left_out, id)?;
        let mut first = None;
        loop {
            let told = next(|| found.try_recv().ok())?;
            if told.search != id {
                continue;
            }
            if !told.files.is_empty() {
                first.get_or_insert(started.elapsed());
            }
            if told.end.is_some() {
                break;
            }
        }
        firsts.push(first.ok_or("nothing was found")?);
        ends.push(started.elapsed());
    }
    limits.say("search_first", "the first result of a search", firsts);
    limits.say("search_end", "the end of a search", ends);
    Ok(())
}

/// What the process takes by the word of the system.
fn weight(what: &str) -> Result<()> {
    let id = std::process::id().to_string();
    let ask = |arguments: &[&str]| -> Result<String> {
        let environment = Environment::inherited();
        let output = environment.command("ps").args(arguments).output()?;
        Ok(String::from_utf8(output.stdout)?)
    };
    let memory: f64 = ask(&["-o", "rss=", "-p", &id])?.trim().parse()?;
    // One line is the head of the table.
    let threads = ask(&["-M", "-p", &id])?.lines().count() - 1;
    println!("{what}: {:.1} MB, {threads} threads", memory / 1024.0);
    Ok(())
}

fn clone(from: &Path, to: &Path) -> Result<()> {
    let done = Environment::inherited()
        .command("git")
        .args(["clone", "--quiet", "--local"])
        .args([from, to])
        .status()?;
    if done.success() {
        Ok(())
    } else {
        Err("the repository cannot be cloned".into())
    }
}

fn main() -> Result<ExitCode> {
    let (mut limits, arguments) = Limits::from_arguments("folder")?;
    let folder = tempfile::tempdir()?;
    paths::Directory::set_home(&folder.path().join("home"))?;
    let default = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let from = arguments.first().map_or(default, String::as_str);
    let from = PathBuf::from(from).canonicalize()?;
    let root = folder.path().canonicalize()?;
    let folders: Vec<_> = (0..FOLDERS)
        .map(|number| root.join(format!("app_{number}")))
        .collect();
    for cwd in &folders {
        clone(&from, cwd)?;
    }

    let programs = Programs {
        shell: Program {
            path: "/bin/cat".to_string(),
            arguments: Vec::new(),
        },
        task: "task".to_string(),
        ghostty: None,
    };
    let database = Database::open(&folder.path().join("aigent.db"))?;
    let local = LocalParts::new(database).with_programs(programs);
    let parts = local.parts();
    weight("without a folder")?;
    let use_it = |cwd: &Path| -> Result<()> {
        parts.repositories.as_ref().ok_or("no git")?.status(cwd)?;
        parts
            .files
            .as_ref()
            .ok_or("no files")?
            .entries(cwd, "", &[])?;
        Ok(())
    };
    use_it(&folders[0])?;
    thread::sleep(Duration::from_secs(2));
    weight("at rest over one folder")?;
    for cwd in &folders[1..] {
        use_it(cwd)?;
    }
    thread::sleep(Duration::from_secs(2));
    weight("at rest over five folders")?;

    let cwd = &folders[0];
    limits.say("key", "a key", keys(&parts, cwd)?);
    search(&parts, cwd, &mut limits)?;
    git(&parts, cwd, &mut limits)?;
    keys_with_saves(&parts, cwd, &mut limits)?;
    Ok(limits.end())
}
