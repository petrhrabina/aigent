//! Moves a copy of a database to the tables of today and compares how many rows there were and are:
//!
//! `cargo run --package db --example migrate -- path/to/aigent.db`
//!
//! The file itself is only read, the copy is in a folder that goes away at the end. Without a path it does
//! nothing. Aigent should not run over the file meanwhile, or the copy can be torn.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};

use db::Database;
use rusqlite::{Connection, OpenFlags};

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    let path = path.ok_or("say the path of the database")?;
    let folder = tempfile::tempdir()?;
    let copy = folder.path().join("copy.db");
    fs::copy(&path, &copy)?;
    // What the database has not written to its file yet.
    let (mut journal, mut of_copy) =
        (path.into_os_string(), copy.clone().into_os_string());
    journal.push("-wal");
    of_copy.push("-wal");
    if Path::new(&journal).exists() {
        fs::copy(&journal, &of_copy)?;
    }

    let (before, old) = counts(&copy)?;
    drop(Database::open(&copy)?);
    let (after, new) = counts(&copy)?;
    println!("version {before} -> {after}");
    let mut is_lost = false;
    for (table, count) in &old {
        let now = new.get(table);
        is_lost |= now != Some(count);
        println!("{table}: {count} -> {now:?}");
    }
    if is_lost {
        return Err("the numbers of rows are not the same".into());
    }
    let connection =
        Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let check: String =
        connection.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    println!("integrity: {check}");
    Ok(())
}

/// The version and the number of rows of each table and view.
fn counts(path: &Path) -> Result<(i64, BTreeMap<String, i64>), Box<dyn Error>> {
    let connection = Connection::open(path)?;
    let version =
        connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let names: Vec<String> = connection
        .prepare("SELECT name FROM sqlite_schema WHERE type IN ('table', 'view')")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut counts = BTreeMap::new();
    for name in names {
        let sql = format!("SELECT count(*) FROM \"{name}\"");
        counts.insert(name, connection.query_row(&sql, [], |row| row.get(0))?);
    }
    Ok((version, counts))
}
