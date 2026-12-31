//! The one SQLite database of the application: its connections, its tables and who hears of a change.
//!
//! Each part of the application asks for its own tables. They are made here, in one history, as they point
//! to each other. What a page of the user can read are the views over them, see [`Changed`].
//!
//! All calls wait for their result, so they do not belong on the thread of the window. Who reads does not
//! wait for who writes.

#![deny(missing_docs)]

mod changed;
mod error;
mod history;
mod id;
mod state;
mod writer;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::{Connection, OpenFlags, Transaction};

use crate::changed::Listeners;
use crate::history::{STEPS, move_on};
use crate::writer::Writer;

pub use changed::Changed;
pub use error::Error;

/// The open database. Copies share it and it closes with the last of them.
#[derive(Clone)]
pub struct Database {
    shared: Arc<Shared>,
}

struct Shared {
    path: PathBuf,
    writer: Writer,
    listeners: Listeners,
}

impl Database {
    /// Opens the database in the file `path`, makes it when there is none, and moves an older one to
    /// the tables of today. The folder has to be there.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be opened or written, or when a newer version of the application
    /// has made it.
    pub fn open(path: &Path) -> Result<Self, Error> {
        Self::open_with(path, STEPS)
    }

    pub(crate) fn open_with(path: &Path, steps: &[&str]) -> Result<Self, Error> {
        let not_opened = |source: Error| Error::NotOpened {
            path: path.to_path_buf(),
            source: Box::new(source),
        };
        let connection = connect(path, steps).map_err(not_opened)?;
        let writer = Writer::start(connection)
            .map_err(|cause| not_opened(Error::NoThread(Arc::new(cause))))?;
        Ok(Self {
            shared: Arc::new(Shared {
                path: path.to_path_buf(),
                writer,
                listeners: Listeners::default(),
            }),
        })
    }

    /// Runs `work` in one transaction on the thread that writes, and returns once it is on the disk.
    /// After an error nothing of it is left. What changes something that a page can read then says so
    /// by [`Self::tell`].
    ///
    /// # Errors
    ///
    /// That of `work`, or [`Error::Failed`] when it cannot be written, or [`Error::Stopped`] after an
    /// earlier write has panicked.
    pub fn write<T, E>(
        &self,
        work: impl FnOnce(&Transaction) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<Error> + Send + 'static,
    {
        self.shared.writer.run(work)
    }

    /// Runs `work` on a connection of its own, which cannot write. It sees the last finished write
    /// and does not wait for the one that runs.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with what SQLite says.
    pub fn read<T>(
        &self,
        work: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, Error> {
        Ok(work(&self.connect_to_read()?)?)
    }

    /// A connection of its own, which cannot write.
    ///
    /// # Errors
    ///
    /// Fails when the file is gone or cannot be read.
    pub fn connect_to_read(&self) -> rusqlite::Result<Connection> {
        let flags =
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        Connection::open_with_flags(&self.shared.path, flags)
    }

    /// Calls `listener` after each change of what a page can read, once it is on the disk. It is called
    /// on the thread that made the change, which waits for it, so it only passes the message on.
    pub fn on_changed(&self, listener: impl Fn(&Changed) + Send + Sync + 'static) {
        self.shared.listeners.add(Arc::new(listener));
    }

    /// Says that some views have other rows. Who has changed their tables calls it after the write.
    pub fn tell(&self, changed: &Changed) {
        if !changed.views.is_empty() {
            self.shared.listeners.tell(changed);
        }
    }
}

/// Makes the tables of today in another database, such as one in the memory that only their shape is asked
/// from.
///
/// # Errors
///
/// Fails when SQLite refuses it.
pub fn make_tables(connection: &mut Connection) -> Result<(), Error> {
    move_on(connection, STEPS)
}

/// The names of all views, for [`Changed`] after a write that can be seen in any of them.
///
/// # Errors
///
/// Fails when the database cannot be read.
pub fn views(connection: &Connection) -> rusqlite::Result<BTreeSet<String>> {
    connection
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'view'")?
        .query_map([], |row| row.get(0))?
        .collect()
}

/// The connection for writing. The file changes only after its version is known to be ours.
fn connect(path: &Path, steps: &[&str]) -> Result<Connection, Error> {
    let mut connection = Connection::open(path)?;
    move_on(&mut connection, steps)?;
    // With the journal WAL a read does not wait for a write.
    connection.pragma_update(None, "journal_mode", "WAL")?;
    Ok(connection)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;

    use serde_json::json;

    use super::*;

    fn open(folder: &Path) -> Database {
        Database::open(&folder.join("aigent.db")).unwrap()
    }

    #[test]
    fn a_read_does_not_wait_for_a_long_write() {
        let folder = tempfile::tempdir().unwrap();
        let database = open(folder.path());
        database.set_state("width", &json!(1)).unwrap();

        let (started, has_started) = mpsc::channel();
        let (finish, may_finish) = mpsc::channel::<()>();
        let writing = thread::spawn({
            let database = database.clone();
            move || {
                database.write(move |transaction| {
                    transaction.execute("UPDATE ui_state SET value = '2'", [])?;
                    // More than fits in the memory of SQLite, so a part is on the disk already.
                    transaction.execute(
                        "INSERT INTO ui_state
                         VALUES ('big', json_quote(hex(zeroblob(4000000))))",
                        [],
                    )?;
                    started.send(()).unwrap();
                    may_finish.recv().unwrap();
                    Ok::<_, Error>(())
                })
            }
        });
        has_started.recv().unwrap();
        // The write is in the middle of its transaction.
        assert_eq!(database.state("width").unwrap(), Some(json!(1)));

        finish.send(()).unwrap();
        writing.join().unwrap().unwrap();
        assert_eq!(database.state("width").unwrap(), Some(json!(2)));
    }

    #[test]
    fn a_failed_write_leaves_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let database = open(folder.path());
        let error = database
            .write(|transaction| {
                transaction.execute("INSERT INTO ui_state VALUES ('a', '1')", [])?;
                transaction.execute("INSERT INTO nowhere VALUES (1)", [])?;
                Ok::<_, Error>(())
            })
            .unwrap_err();
        assert!(error.to_string().contains("nowhere"), "{error:?}");
        assert_eq!(database.state("a").unwrap(), None);
        database.set_state("a", &json!(2)).unwrap();
    }

    #[test]
    fn foreign_keys_hold() {
        let folder = tempfile::tempdir().unwrap();
        let database = open(folder.path());
        let error = database
            .write(|transaction| {
                transaction.execute_batch(
                    "CREATE TABLE child (of TEXT REFERENCES workspace);
                     INSERT INTO child VALUES ('nobody');",
                )?;
                Ok::<_, Error>(())
            })
            .unwrap_err();
        assert!(error.to_string().contains("FOREIGN KEY"), "{error:?}");
    }

    #[test]
    fn a_read_cannot_write() {
        let folder = tempfile::tempdir().unwrap();
        let database = open(folder.path());
        let result = database.read(|connection| {
            connection.execute("INSERT INTO ui_state VALUES ('a', '1')", [])
        });
        let error = result.unwrap_err();
        assert!(error.to_string().contains("readonly"), "{error:?}");
    }

    #[test]
    fn after_a_panic_writes_fail_and_reads_go_on() {
        let folder = tempfile::tempdir().unwrap();
        let database = open(folder.path());
        database.set_state("a", &json!(1)).unwrap();
        let broken = database.write::<(), Error>(|transaction| {
            transaction.execute("DELETE FROM ui_state", [])?;
            panic!("the test wants it")
        });
        assert!(matches!(broken, Err(Error::Stopped)));
        let next = database.set_state("a", &json!(2)).unwrap_err();
        assert!(next.to_string().contains("starts again"), "{next}");
        assert_eq!(database.state("a").unwrap(), Some(json!(1)));
    }

    #[test]
    fn the_last_copy_ends_the_thread_and_closes_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let database = open(folder.path());
        let copy = database.clone();
        drop(database);
        copy.set_state("a", &json!(1)).unwrap();
        // The journal goes away with the last connection.
        assert!(folder.path().join("aigent.db-wal").exists());
        drop(copy);
        assert!(!folder.path().join("aigent.db-wal").exists());
    }

    // The steps of the tables.

    const NOTES: &str =
        "CREATE TABLE note (id INTEGER PRIMARY KEY, text TEXT NOT NULL) STRICT;
         INSERT INTO note VALUES (1, 'first');";
    const TAGS: &str =
        "CREATE TABLE tag (note INTEGER NOT NULL REFERENCES note ON DELETE CASCADE);
         INSERT INTO tag VALUES (1);";

    /// What a query returns from the file, by a connection that is not of the store.
    fn read(path: &Path, sql: &str) -> i64 {
        let connection = Connection::open(path).unwrap();
        connection.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    fn version(path: &Path) -> i64 {
        read(path, "PRAGMA user_version")
    }

    fn fails(path: &Path, steps: &[&str]) -> Error {
        let error = Database::open_with(path, steps)
            .err()
            .expect("it must fail");
        assert!(error.to_string().contains(&path.display().to_string()));
        error
    }

    #[test]
    fn an_older_database_gets_only_the_steps_it_lacks() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("aigent.db");
        drop(Database::open_with(&path, &[NOTES]).unwrap());
        assert_eq!(version(&path), 1);

        // Taken again, the first step would fail.
        drop(Database::open_with(&path, &[NOTES, TAGS]).unwrap());
        assert_eq!(version(&path), 2);
        assert_eq!(read(&path, "SELECT count(*) FROM note, tag"), 1);
    }

    #[test]
    fn a_failed_step_leaves_the_state_before_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("aigent.db");
        drop(Database::open_with(&path, &[NOTES]).unwrap());

        let broken = "DELETE FROM note; INSERT INTO nowhere VALUES (1);";
        let error = fails(&path, &[NOTES, TAGS, broken]);
        assert!(loadable::causes(&error)[0].contains("nowhere"), "{error:?}");

        // The step before the broken one holds.
        assert_eq!(version(&path), 2);
        assert_eq!(read(&path, "SELECT count(*) FROM note"), 1);
    }

    #[test]
    fn a_newer_database_is_refused_and_stays_as_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("aigent.db");
        let connection = Connection::open(&path).unwrap();
        connection.execute_batch(NOTES).unwrap();
        connection.pragma_update(None, "user_version", 9).unwrap();
        connection.close().unwrap();
        let before = fs::read(&path).unwrap();

        let error = fails(&path, STEPS);
        let cause = &loadable::causes(&error)[0];
        assert!(cause.contains("version 9"), "{cause}");
        assert!(cause.contains("newer Aigent"), "{cause}");
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_table_made_anew_keeps_what_points_to_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("aigent.db");
        let anew = "CREATE TABLE next (id INTEGER PRIMARY KEY, text TEXT);
                    INSERT INTO next SELECT * FROM note;
                    DROP TABLE note;
                    ALTER TABLE next RENAME TO note;";
        drop(Database::open_with(&path, &[NOTES, TAGS, anew]).unwrap());
        assert_eq!(read(&path, "SELECT count(*) FROM note, tag"), 1);
    }

    #[test]
    fn a_step_that_leaves_a_record_pointing_to_nothing_fails() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("aigent.db");
        let error = fails(&path, &[NOTES, TAGS, "DELETE FROM note;"]);
        assert!(loadable::causes(&error)[0].contains("Step 3"), "{error:?}");
        assert_eq!(version(&path), 2);
        assert_eq!(read(&path, "SELECT count(*) FROM note"), 1);
    }
}
