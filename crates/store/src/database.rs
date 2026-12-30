//! The connections: one that writes, on a thread of its own, and one for each read.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
};

use domain::{BackendError, ErrorKind, Result};
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use crate::{
    fault::{Attempt, Fault},
    migrations::{STEPS, migrate},
    schema::Schemas,
    views::{Listeners, ViewsChanged},
};

/// The open database. Copies share it and it closes with the last of them.
#[derive(Clone)]
pub struct Store {
    shared: Arc<Shared>,
}

struct Shared {
    path: PathBuf,
    writer: Writer,
    schemas: Schemas,
    listeners: Listeners,
}

impl Store {
    /// Opens the database in the file `path`, makes it when there is none, and moves an older one to
    /// the tables of today. The folder has to be there.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be opened or written, or when a newer version of the application
    /// has made it.
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with(path, STEPS)
    }

    pub(crate) fn open_with(path: &Path, steps: &[&str]) -> Result<Self> {
        let what_failed =
            || format!("The database {} could not be opened", path.display());
        let connection = connect(path, steps).map_err(|fault| match fault {
            Fault::Told(cause) => BackendError::failed(what_failed(), cause),
            Fault::Sql(cause) => BackendError::failed(what_failed(), cause),
        })?;
        let writer = Writer::start(connection)
            .map_err(|cause| BackendError::failed(what_failed(), cause))?;
        Ok(Self {
            shared: Arc::new(Shared {
                path: path.to_path_buf(),
                writer,
                schemas: Schemas::default(),
                listeners: Listeners::default(),
            }),
        })
    }

    /// Runs `work` in one transaction on the thread that writes, and returns once it is on the disk.
    /// After an error nothing of it is left. What changes something that a page can read then says so
    /// by [`Store::tell`].
    pub(crate) fn write<T: Send + 'static>(
        &self,
        what_failed: &str,
        work: impl FnOnce(&Transaction) -> Attempt<T> + Send + 'static,
    ) -> Result<T> {
        self.shared
            .writer
            .run(work)
            .map_err(|fault| fault.told(what_failed))
    }

    /// Runs `work` on a connection of its own, which cannot write. It sees the last finished write
    /// and does not wait for the one that runs.
    pub(crate) fn read<T>(
        &self,
        what_failed: &str,
        work: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T> {
        self.connect_to_read()
            .and_then(|connection| work(&connection))
            .map_err(|cause| BackendError::failed(what_failed, cause))
    }

    pub(crate) fn connect_to_read(&self) -> rusqlite::Result<Connection> {
        let flags =
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        Connection::open_with_flags(&self.shared.path, flags)
    }

    pub(crate) fn schemas(&self) -> &Schemas {
        &self.shared.schemas
    }

    /// Calls `listener` after each change of what a page can read, once it is on the disk. It is called
    /// on the thread that made the change, which waits for it, so it only passes the message on.
    pub fn on_views_changed(
        &self,
        listener: impl Fn(&ViewsChanged) + Send + Sync + 'static,
    ) {
        self.shared.listeners.add(Arc::new(listener));
    }

    pub(crate) fn tell(&self, change: &ViewsChanged) {
        if !change.views.is_empty() {
            self.shared.listeners.tell(change);
        }
    }
}

/// The connection for writing. The file changes only after its version is known to be ours.
fn connect(path: &Path, steps: &[&str]) -> Attempt<Connection> {
    let mut connection = Connection::open(path)?;
    migrate(&mut connection, steps)?;
    // With the journal WAL a read does not wait for a write.
    connection.pragma_update(None, "journal_mode", "WAL")?;
    Ok(connection)
}

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

/// The thread that writes. It ends, and closes its connection, when the writer is dropped.
struct Writer {
    /// Both are here until the drop.
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    fn start(mut connection: Connection) -> std::io::Result<Self> {
        let (jobs, waiting): (_, Receiver<Job>) = mpsc::channel();
        let thread =
            thread::Builder::new()
                .name("store writer".into())
                .spawn(move || {
                    for job in waiting {
                        job(&mut connection);
                    }
                })?;
        Ok(Self {
            jobs: Some(jobs),
            thread: Some(thread),
        })
    }

    fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Transaction) -> Attempt<T> + Send + 'static,
    ) -> Attempt<T> {
        let (answer, answered) = mpsc::channel();
        let job: Job = Box::new(move |connection| {
            if answer.send(in_transaction(connection, work)).is_err() {
                tracing::error!("nobody waits for the result of a write");
            }
        });
        // Both fail only when an earlier write panicked, and the thread ended with it.
        let gone = || {
            BackendError::new(
                ErrorKind::Failed,
                "The database cannot be changed until Aigent starts again",
            )
        };
        let jobs = self.jobs.as_ref().ok_or_else(gone)?;
        jobs.send(job).map_err(|_| gone())?;
        answered.recv().map_err(|_| gone())?
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // Without a sender the thread has nothing to wait for.
        drop(self.jobs.take());
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("the thread that writes to the database panicked");
        }
    }
}

fn in_transaction<T>(
    connection: &mut Connection,
    work: impl FnOnce(&Transaction) -> Attempt<T>,
) -> Attempt<T> {
    let transaction =
        connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let value = work(&transaction)?;
    transaction.commit()?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn open(folder: &Path) -> Store {
        Store::open(&folder.join("aigent.db")).unwrap()
    }

    #[test]
    fn a_read_does_not_wait_for_a_long_write() {
        let folder = tempfile::tempdir().unwrap();
        let store = open(folder.path());
        store.set_ui_state("width", &json!(1)).unwrap();

        let (started, has_started) = mpsc::channel();
        let (finish, may_finish) = mpsc::channel::<()>();
        let writing = thread::spawn({
            let store = store.clone();
            move || {
                store.write("long", move |transaction| {
                    transaction.execute("UPDATE ui_state SET value = '2'", [])?;
                    // More than fits in the memory of SQLite, so a part is on the disk already.
                    transaction.execute(
                        "INSERT INTO ui_state
                         VALUES ('big', json_quote(hex(zeroblob(4000000))))",
                        [],
                    )?;
                    started.send(()).unwrap();
                    may_finish.recv().unwrap();
                    Ok(())
                })
            }
        });
        has_started.recv().unwrap();
        // The write is in the middle of its transaction.
        assert_eq!(store.ui_state("width").unwrap(), Some(json!(1)));

        finish.send(()).unwrap();
        writing.join().unwrap().unwrap();
        assert_eq!(store.ui_state("width").unwrap(), Some(json!(2)));
    }

    #[test]
    fn a_failed_write_leaves_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let store = open(folder.path());
        let error = store
            .write("The test failed", |transaction| {
                transaction.execute("INSERT INTO ui_state VALUES ('a', '1')", [])?;
                transaction.execute("INSERT INTO nowhere VALUES (1)", [])?;
                Ok(())
            })
            .unwrap_err();
        assert_eq!(error.message, "The test failed");
        assert!(error.causes()[0].contains("nowhere"), "{error:?}");
        assert_eq!(store.ui_state("a").unwrap(), None);
        store.set_ui_state("a", &json!(2)).unwrap();
    }

    #[test]
    fn foreign_keys_hold() {
        let folder = tempfile::tempdir().unwrap();
        let store = open(folder.path());
        let error = store
            .write("The test failed", |transaction| {
                transaction.execute_batch(
                    "CREATE TABLE child (of TEXT REFERENCES workspace);
                     INSERT INTO child VALUES ('nobody');",
                )?;
                Ok(())
            })
            .unwrap_err();
        assert!(error.causes()[0].contains("FOREIGN KEY"), "{error:?}");
    }

    #[test]
    fn a_read_cannot_write() {
        let folder = tempfile::tempdir().unwrap();
        let store = open(folder.path());
        let result = store.read("The test failed", |connection| {
            connection.execute("INSERT INTO ui_state VALUES ('a', '1')", [])
        });
        let error = result.unwrap_err();
        assert!(error.causes()[0].contains("readonly"), "{error:?}");
    }

    #[test]
    fn after_a_panic_writes_fail_and_reads_go_on() {
        let folder = tempfile::tempdir().unwrap();
        let store = open(folder.path());
        store.set_ui_state("a", &json!(1)).unwrap();
        let broken = store.write::<()>("broken", |transaction| {
            transaction.execute("DELETE FROM ui_state", [])?;
            panic!("the test wants it")
        });
        assert_eq!(broken.unwrap_err().kind, ErrorKind::Failed);
        let next = store.set_ui_state("a", &json!(2)).unwrap_err();
        assert!(next.message.contains("starts again"), "{next}");
        assert_eq!(store.ui_state("a").unwrap(), Some(json!(1)));
    }

    #[test]
    fn the_last_copy_ends_the_thread_and_closes_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let store = open(folder.path());
        let copy = store.clone();
        drop(store);
        copy.set_ui_state("a", &json!(1)).unwrap();
        // The journal goes away with the last connection.
        assert!(folder.path().join("aigent.db-wal").exists());
        drop(copy);
        assert!(!folder.path().join("aigent.db-wal").exists());
    }
}
