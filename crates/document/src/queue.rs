//! The queue of one open file: its edits, saves and readings of the disk go one after another, in the
//! order they were asked for. What another file does is nothing to it.

use std::io;
use std::time::Duration;

use buffer::Saved;
use buffer::disk::{DiskStamp, OnDisk};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use floem_rope::{Rope, RopeDelta};
use lsp::{CopyEnded, Question};

/// How long an answer may take. A longer one is an error, or a disk that hangs would be waited for for
/// ever. A large file on a slow disk fits into it.
const LIMIT: Duration = Duration::from_secs(30);

/// What the thread of a file is to do.
pub(crate) enum Job {
    /// The text is another one after these edits, by the change `rev`.
    Changed {
        deltas: Vec<RopeDelta>,
        text: Rope,
        rev: u64,
    },
    /// The text comes from this state of the disk.
    ComesFrom(DiskStamp),
    /// The text is that of the disk, which another program has written.
    TookDiskText,
    /// Writes the text of the change `rev`.
    Save { rev: u64, end: Sender<SaveEnd> },
    /// Reads the file, `None` when there is none.
    Read(Sender<io::Result<Option<OnDisk>>>),
    /// Asks the language servers about the text that the changes before it have made.
    Ask(Question),
    /// Drops the sender, for who waits until all before it is done.
    Reach(Sender<()>),
    /// Another program could have changed the file.
    Look,
    /// Nobody has it open any more.
    Close,
}

/// How a save ended, with what the text comes from after it.
pub(crate) type SaveEnd = anyhow::Result<(Saved, DiskStamp)>;

/// Why there is no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum NoAnswer {
    #[error("the file is not open any more")]
    Ended,
    #[error("the disk has not answered in {LIMIT:?}")]
    Late,
}

/// The way to the thread of a file. It has no limit, so nothing here waits for the disk but
/// [`Self::wait`].
#[derive(Clone)]
pub(crate) struct Queue(Sender<Job>);

impl Queue {
    pub(crate) fn new() -> (Self, Receiver<Job>) {
        let (sender, jobs) = unbounded();
        (Self(sender), jobs)
    }

    pub(crate) fn send(&self, job: Job) -> Result<(), CopyEnded> {
        self.0.send(job).map_err(|_| CopyEnded)
    }

    /// Asks at once, the answer is waited for elsewhere.
    pub(crate) fn ask<T>(
        &self,
        job: impl FnOnce(Sender<T>) -> Job,
    ) -> Result<Asked<T>, CopyEnded> {
        let (sender, answer) = bounded(1);
        self.send(job(sender))?;
        Ok(Asked(answer))
    }

    /// Waits until all that was sent before is done, or the thread has ended.
    pub(crate) fn wait(&self) -> Result<(), NoAnswer> {
        let Ok(asked) = self.ask(Job::Reach) else {
            return Ok(());
        };
        match asked.wait() {
            // The drop of the other end is the answer.
            Ok(()) | Err(NoAnswer::Ended) => Ok(()),
            Err(NoAnswer::Late) => Err(NoAnswer::Late),
        }
    }
}

/// A question whose answer is on its way.
pub(crate) struct Asked<T>(Receiver<T>);

impl<T> Asked<T> {
    /// The answer, which belongs to a background thread.
    pub(crate) fn wait(self) -> Result<T, NoAnswer> {
        self.0.recv_timeout(LIMIT).map_err(|error| match error {
            RecvTimeoutError::Disconnected => NoAnswer::Ended,
            RecvTimeoutError::Timeout => NoAnswer::Late,
        })
    }
}
