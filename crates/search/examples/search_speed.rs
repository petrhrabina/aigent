//! How long a search takes in the files of a folder, by default those of this repository: the list
//! of files, the first result and the end. And the matching of names with a hundred thousand of
//! them, on the disk and in the memory.
//!
//! `cargo run --profile fastdev -p search --example search_speed [-- folder]`

use std::env;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use buffer::OpenFiles;
use futures::channel::mpsc::UnboundedReceiver;
use search::{Found, Id, LocalSearcher, Query, Searcher};

const MANY: usize = 100_000;

fn ms(time: Duration) -> String {
    format!("{:.1} ms", time.as_secs_f64() * 1000.0)
}

fn paths(
    searcher: &LocalSearcher,
    cwd: &Path,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let started = Instant::now();
    let listing = searcher.paths(cwd, &[])?;
    let count = listing.items.len();
    println!("the list of {count} files: {}", ms(started.elapsed()));
    Ok(listing.items)
}

fn search(
    searcher: &LocalSearcher,
    events: &mut UnboundedReceiver<Found>,
    cwd: &Path,
    text: &str,
    is_regex: bool,
    left_out: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    let query = Query {
        text: text.to_string(),
        is_regex,
        ..Query::default()
    };
    let started = Instant::now();
    let id = Id::next();
    searcher.start(cwd, &query, left_out, id)?;
    let (mut first, mut batches, mut files, mut matches) = (None, 0, 0, 0);
    loop {
        let Ok(event) = events.try_recv() else {
            std::thread::sleep(Duration::from_micros(100));
            continue;
        };
        let Found {
            search,
            files: found,
            end,
        } = event;
        if search != id {
            continue;
        }
        batches += 1;
        files += found.len();
        let lines = found.iter().flat_map(|it| &it.lines);
        matches += lines.map(|it| it.ranges.len()).sum::<usize>();
        if !found.is_empty() {
            first.get_or_insert(started.elapsed());
        }
        if let Some(end) = end {
            println!(
                "{text:?}: first {}, end {} ({end:?}), {matches} matches in {files} \
                 files, {batches} batches",
                first.map_or("none".to_string(), ms),
                ms(started.elapsed()),
            );
            return Ok(());
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = tempfile::tempdir()?;
    let searcher = LocalSearcher::new(OpenFiles::default());
    let mut events = searcher.found();
    let default = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let cwd = env::args().nth(1).unwrap_or_else(|| default.to_string());
    let cwd = PathBuf::from(cwd).canonicalize()?;
    // The first time also reads the disk.
    paths(&searcher, &cwd)?;
    paths(&searcher, &cwd)?;
    // As the settings have it when the user has set nothing.
    let default_left_out = [".git".to_string()];
    for (text, is_regex) in [
        ("struct", false),
        ("nothing has this text in it", false),
        ("fn \\w+_search\\(", true),
        ("e", false),
    ] {
        search(
            &searcher,
            &mut events,
            &cwd,
            text,
            is_regex,
            &default_left_out,
        )?;
    }
    // The folder of git is the first by its name and can have more files than the rest.
    println!("the same with the folder of git:");
    search(&searcher, &mut events, &cwd, "struct", false, &[])?;

    let many = folder.path().join("many");
    for number in 0..MANY {
        let path = many.join(format!(
            "packages/part_{}/src/module_{}/component_{number}.tsx",
            number / 1000,
            number / 50
        ));
        if number % 50 == 0
            && let Some(parent) = path.parent()
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, "export const value = 1\n")?;
    }
    let names = paths(&searcher, &many)?;
    for query in [
        "c",
        "comp",
        "part12 component 99",
        "component_99999.tsx",
        "zzz",
    ] {
        let started = Instant::now();
        let found = fuzzy::best(query, names.iter().map(String::as_str), 100);
        println!(
            "{query:?}: {} found, {}",
            found.len(),
            ms(started.elapsed())
        );
    }
    search(
        &searcher,
        &mut events,
        &many,
        "nothing has this text in it",
        false,
        &[],
    )?;
    Ok(())
}
