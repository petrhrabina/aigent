//! What the engine and its runs share.

use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};

use fs::{File, OpenOptions, TryLockError};
use parking_lot::{Condvar, Mutex};
use project::ProjectId;
use record::Records;
use workspace::WorkspaceId;
use worktree::WorktreeId;

use crate::{
    Error, News, RunId, State, WorkflowId,
    brick::Bricks,
    definition::StepDefinition,
    stop::Stop,
    table::{StepRow, Table},
};

/// Held by the process that carries the run out. The system lets it go when the process ends in any
/// way.
const LOCK: &str = "lock";

/// In words for the user, on the step that ran.
pub(crate) const INTERRUPTED: &str = "Aigent has ended while the workflow was running. It does not go \
on by itself, start it again";

pub(crate) struct Shared {
    pub(crate) table: Table,
    pub(crate) records: Records,
    pub(crate) bricks: Bricks,
    pub(crate) schemas: PathBuf,
    pub(crate) runs: PathBuf,
    pub(crate) changed: events::Sender<News>,
    pub(crate) live: Mutex<HashMap<RunId, Live>>,
    /// Woken when a run leaves `live`.
    pub(crate) left: Condvar,
    pub(crate) is_ending: AtomicBool,
}

/// A run that this process carries out.
pub(crate) struct Live {
    pub(crate) workflow: WorkflowId,
    pub(crate) workspace: WorkspaceId,
    pub(crate) project: ProjectId,
    pub(crate) worktree: Option<WorktreeId>,
    /// Of the workflow.
    pub(crate) name: String,
    pub(crate) stop: Stop,
}

impl Shared {
    pub(crate) fn is_ending(&self) -> bool {
        self.is_ending.load(Ordering::Relaxed)
    }

    pub(crate) fn tell(&self, workspace: &WorkspaceId) {
        self.changed.send(&News::Run {
            workspace: workspace.clone(),
        });
    }

    /// The run has ended and all of it is written.
    pub(crate) fn forget(&self, run: &RunId) {
        self.live.lock().remove(run);
        self.left.notify_all();
    }

    pub(crate) fn folder(&self, run: &RunId) -> PathBuf {
        self.runs.join(run.as_str())
    }

    /// Ends the runs that no process carries out any more.
    pub(crate) fn interrupt_left(&self) -> Result<(), Error> {
        for run in self.table.running_runs()? {
            let folder = self.folder(&run);
            match is_locked(&folder) {
                Ok(false) => {}
                // Another Aigent over the same home folder.
                Ok(true) => continue,
                Err(error) => {
                    tracing::warn!(%run, %error, "the lock of a run cannot be read");
                }
            }
            let last = last_change(&folder);
            self.table.interrupt_run(&run, INTERRUPTED, last)?;
            tracing::warn!(%run, "a run has ended with an earlier Aigent");
        }
        Ok(())
    }
}

pub(crate) fn waiting(step: &StepDefinition) -> StepRow {
    StepRow {
        step: step.id.clone(),
        state: State::Waiting,
        started: None,
        ended: None,
        cost_usd: 0.0,
        output: None,
        error: None,
    }
}

/// Takes the run for this process.
pub(crate) fn lock(folder: &Path) -> io::Result<File> {
    let file = open_lock(folder)?;
    file.try_lock()?;
    Ok(file)
}

fn is_locked(folder: &Path) -> io::Result<bool> {
    if !fs::exists(folder.join(LOCK))? {
        return Ok(false);
    }
    match open_lock(folder)?.try_lock() {
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

fn open_lock(folder: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    options.open(folder.join(LOCK))
}

/// The last time something was written in the folder of a run, which is the last thing known of it.
fn last_change(folder: &Path) -> SystemTime {
    let times = fs::read_dir(folder).and_then(|entries| {
        entries
            .map(|entry| entry?.metadata()?.modified())
            .collect::<io::Result<Vec<_>>>()
    });
    match times {
        Ok(times) => times.into_iter().max(),
        Err(error) => {
            let folder = folder.display();
            tracing::debug!(%folder, %error, "it is not known when a run has ended");
            None
        }
    }
    .unwrap_or(SystemTime::UNIX_EPOCH)
}
