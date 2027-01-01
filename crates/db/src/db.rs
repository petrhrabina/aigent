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

    /// What a query returns as JSON, a row in each.
    fn rows(path: &Path, sql: &str) -> Vec<String> {
        let connection = Connection::open(path).unwrap();
        let mut query = connection.prepare(sql).unwrap();
        let rows = query.query_map([], |row| row.get(0)).unwrap();
        rows.collect::<rusqlite::Result<_>>().unwrap()
    }

    /// The last version whose workspaces did not know of a repository.
    const BEFORE_MAIN: usize = 7;

    const OLD: &str = r#"
        INSERT INTO workspace (id, name, cwd, position) VALUES
            ('a', 'App', '/app', 0), ('b', 'Bare', '/bare', 1), ('w', 'Own', '/app-w', 2);
        INSERT INTO ui_state VALUES ('layout', '{"workspace":"a"}');
        INSERT INTO project (id, cwd, name) VALUES ('p', '/app', 'P'), ('q', '/gone', 'Q');
        INSERT INTO worktree VALUES ('/app/x', '/app', 'p'), ('/app/y', '/app', NULL);
        INSERT INTO thread_meta (conversation, workspace, cwd, project, placed, draft) VALUES
            ('1', 'a', '/app/x', 'p', 1, 'text'), ('2', 'a', '/app', NULL, 1, ''),
            ('3', NULL, '/gone', NULL, 0, 'waits'), ('4', 'w', '/app-w', NULL, 0, 'own');
        INSERT INTO record (kind, workspace, cwd, project, key, data, time) VALUES
            ('price', 'a', NULL, 'p', 'k', '{}', 1), ('price', 'w', NULL, NULL, 'k', '{}', 2),
            ('price', NULL, '/gone', NULL, 'k', '{}', 3);
        INSERT INTO workflow VALUES
            ('f', 'a', NULL, 'p', 'F', '{}'), ('g', NULL, '/gone', NULL, 'G', '{}');
        INSERT INTO run
            (id, workflow, workspace, cwd, project, worktree, name, definition, input, state, started,
             ended, archived)
            VALUES ('z', 'f', 'a', NULL, 'p', NULL, 'F', '{}', NULL, 'failed', 1, NULL, 0),
                ('r', 'f', 'a', NULL, 'p', '/app/x', 'F', '{"a":1}', '{"b":2}', 'done', 1, 5, 1),
                ('s', 'g', NULL, '/gone', 'q', NULL, 'G', '{}', NULL, 'done', 2, 3, 0);
        INSERT INTO run_step (run, position, step, state, started, ended, cost_usd, output, error) VALUES
            ('r', 0, 'one', 'done', 1, 2, 0.5, '{"c":3}', NULL), ('r', 1, 'two', 'failed', 2, 3, 0, NULL, 'no'),
            ('s', 0, 'one', 'done', NULL, NULL, 0.25, NULL, NULL);
    "#;

    /// A database of the version before the main folder of a workspace was known, moved on.
    fn moved_on(path: &Path) -> Vec<(String, Vec<String>)> {
        drop(Database::open_with(path, &STEPS[..BEFORE_MAIN]).unwrap());
        Connection::open(path).unwrap().execute_batch(OLD).unwrap();
        let known = [
            "json_array(id, name, cwd, position) FROM workspace",
            "json_array(key, value) FROM ui_state",
            "json_array(id, cwd, name) FROM project",
            "json_array(cwd, main, project) FROM worktree",
            "json_array(conversation, workspace, cwd, project, placed, draft) FROM thread_meta",
            "json_array(kind, workspace, cwd, project, key, data, time) FROM record",
            "json_array(id, workspace, cwd, project, name, definition) FROM workflow",
            "json_array(rowid, id, workflow, workspace, cwd, project, worktree, name, definition, input, state,
                        started, ended, archived) FROM run",
            "json_array(run, position, step, state, started, ended, cost_usd, output, error) FROM run_step",
            "json_array(id, name, cwd, position) FROM workspaces",
            "json_array(id, workspace, project, cwd, unread) FROM threads",
            "json_array(id, workspace, name) FROM projects",
            "json_array(id, workflow, workspace, project, name, state, started, ended, cost_usd) FROM runs",
        ]
        .map(|it| format!("SELECT {it} ORDER BY 1"));
        let all = known.map(|sql| {
            let rows = rows(path, &sql);
            assert!(!rows.is_empty(), "{sql}");
            (sql, rows)
        });
        drop(Database::open(path).unwrap());
        all.to_vec()
    }

    #[test]
    fn workspaces_get_their_main_folder_and_nothing_is_lost() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("aigent.db");
        for (sql, before) in moved_on(&path) {
            assert_eq!(rows(&path, &sql), before, "{sql}");
        }
        assert_eq!(
            read(&path, "SELECT count(*) FROM workspace WHERE main = cwd"),
            3
        );
        // Nobody knows the profile of a thread from before.
        let unknown = "SELECT count(*) FROM thread_meta
                       WHERE profile IS NULL AND config_dir IS NULL";
        assert_eq!(read(&path, unknown), 4);
    }

    #[test]
    fn what_is_of_a_repository_is_never_of_its_worktree() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("aigent.db");
        moved_on(&path);
        let connection = Connection::open(&path).unwrap();
        connection
            .pragma_update(None, "foreign_keys", true)
            .unwrap();
        let run = |sql: &str| connection.execute_batch(sql);
        let add = "INSERT INTO workspace (id, name, cwd, main, position) VALUES";
        run(&format!("{add} ('x', 'X', '/app/x', '/app', 3)")).unwrap();
        for refused in [
            "INSERT INTO record (kind, workspace, data, time) VALUES ('price', 'x', '{}', 1)",
            "INSERT INTO workflow VALUES ('h', 'x', NULL, NULL, 'H', '{}')",
            "INSERT INTO run (id, workflow, workspace, project, name, definition, state, started)
             VALUES ('t', 'f', 'x', 'p', 'F', '{}', 'done', 1)",
        ] {
            let error = run(refused).unwrap_err().to_string();
            assert!(error.contains("not of its worktree"), "{error}");
        }
        // For a template nothing has changed.
        let seen =
            "SELECT json_array(id, position) FROM workspaces ORDER BY position";
        let seen = || rows(&path, seen);
        assert_eq!(seen(), [r#"["a",0]"#, r#"["b",1]"#, r#"["w",2]"#]);

        // A workspace by itself goes, and its folder comes back as a worktree: what it had waits on.
        run("DELETE FROM workspace WHERE id = 'w'").unwrap();
        run(&format!("{add} ('v', 'V', '/app-w', '/app', 2)")).unwrap();
        let owner = "SELECT json_array(workspace, cwd) FROM record WHERE time = 2";
        assert_eq!(rows(&path, owner), [r#"[null,"/app-w"]"#]);

        // The repository goes with its worktrees, and has all again when it comes back.
        run("DELETE FROM workspace WHERE id = 'a'").unwrap();
        assert_eq!(seen(), [r#"["b",0]"#]);
        assert_eq!(read(&path, "SELECT count(*) FROM workspace"), 1);
        run(&format!("{add} ('n', 'N', '/app', NULL, 1)")).unwrap();
        for table in ["record", "workflow", "run"] {
            let sql = format!("SELECT count(*) FROM {table} WHERE workspace = 'n'");
            let count = if table == "run" { 2 } else { 1 };
            assert_eq!(read(&path, &sql), count, "{table}");
        }
        assert_eq!(
            read(&path, "SELECT count(*) FROM projects WHERE workspace = 'n'"),
            1
        );
    }

    #[test]
    fn a_run_needs_no_project_and_its_steps_go_with_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("aigent.db");
        moved_on(&path);
        let connection = Connection::open(&path).unwrap();
        connection
            .pragma_update(None, "foreign_keys", true)
            .unwrap();
        let add = "INSERT INTO run (id, workflow, workspace, name, definition, state, started)
                   VALUES ('t', 'f', 'a', 'F', '{}', 'done', 9);
                   INSERT INTO run_step (run, position, step, state) VALUES ('t', 0, 'one', 'done');";
        connection.execute_batch(add).unwrap();
        let seen =
            "SELECT count(*) FROM runs WHERE project IS NULL AND workspace = 'a'";
        assert_eq!(read(&path, seen), 1);
        let steps = || read(&path, "SELECT count(*) FROM run_step");
        assert_eq!(steps(), 4);
        connection
            .execute_batch("DELETE FROM run WHERE id = 'r'")
            .unwrap();
        assert_eq!(steps(), 2);
        let index = "SELECT count(*) FROM sqlite_schema WHERE name = 'run_owner'";
        assert_eq!(read(&path, index), 1);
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
        connection
            .pragma_update(None, "user_version", 1000)
            .unwrap();
        connection.close().unwrap();
        let before = fs::read(&path).unwrap();

        let error = fails(&path, STEPS);
        let cause = &loadable::causes(&error)[0];
        assert!(cause.contains("version 1000"), "{cause}");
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
