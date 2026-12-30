//! The thread that writes. One writes at a time, as SQLite has it anyway.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::Error;

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

/// The thread that writes. It ends, and closes its connection, when the writer is dropped.
pub(crate) struct Writer {
    /// Both are here until the drop.
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    pub(crate) fn start(mut connection: Connection) -> std::io::Result<Self> {
        let (jobs, waiting): (_, Receiver<Job>) = mpsc::channel();
        let thread =
            thread::Builder::new()
                .name("database".into())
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

    pub(crate) fn run<T, E>(
        &self,
        work: impl FnOnce(&Transaction) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<Error> + Send + 'static,
    {
        let (answer, answered) = mpsc::channel();
        let job: Job = Box::new(move |connection| {
            if answer.send(in_transaction(connection, work)).is_err() {
                tracing::error!("nobody waits for the result of a write");
            }
        });
        // Both fail only when an earlier write panicked, and the thread ended with it.
        let gone = || E::from(Error::Stopped);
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

fn in_transaction<T, E: From<Error>>(
    connection: &mut Connection,
    work: impl FnOnce(&Transaction) -> Result<T, E>,
) -> Result<T, E> {
    let failed = |error| E::from(Error::from(error));
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(failed)?;
    let value = work(&transaction)?;
    transaction.commit().map_err(failed)?;
    Ok(value)
}
