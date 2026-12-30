//! git by the proxy of each folder, which keeps its state up to date.

use std::collections::HashMap;
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crossbeam_channel::{Receiver, bounded, select};
use events::Sender;
use futures::channel::mpsc::UnboundedReceiver;
use git2::{ErrorCode, Repository, RepositoryOpenFlags};
use parking_lot::Mutex;
use root::{Line, Listener, Roots};
use rpc::{
    core::CoreNotification,
    proxy::{ProxyRequest, ProxyResponse},
    source_control::{self as told, DiffInfo, FileDiff},
};

use crate::{
    Change, ChangeKind, Changed, Error, LeftOut, LineCounts, Operation, Patch,
    PatchFile, Repositories, Staged, Status,
};

/// The repositories on the disk.
pub struct LocalRepositories {
    roots: Roots,
    known: Known,
    events: Sender<Changed>,
    /// Set once the environment of the login shell is known.
    environment: Arc<OnceLock<()>>,
}

impl LocalRepositories {
    /// What changes a repository waits until `environment` is set: the hooks and the programs that sign
    /// and filter need it.
    #[must_use]
    pub fn new(roots: Roots, environment: Arc<OnceLock<()>>) -> Self {
        let (known, events) = (Known::default(), Sender::default());
        let (hearing, telling) = (known.clone(), events.clone());
        roots.listen(move |cwd, line| hearing.hears(cwd, line, telling.clone()));
        Self {
            roots,
            known,
            events,
            environment,
        }
    }

    /// Has git change the repository of the folder, and waits as long as it takes.
    fn change(
        &self,
        cwd: &Path,
        request: ProxyRequest,
        failure: &str,
    ) -> Result<(), Error> {
        self.environment.wait();
        let changed = self.roots.ask(cwd, |root| root.request_long(request));
        match changed {
            Ok(_) => Ok(()),
            Err(error) => Err(Error::of_answer(failure, error)),
        }
    }
}

impl Repositories for LocalRepositories {
    fn changed(&self) -> UnboundedReceiver<Changed> {
        self.events.subscribe()
    }

    fn status(&self, cwd: &Path) -> Result<Status, Error> {
        let what = || format!("The changes in {} are not known", cwd.display());
        // It starts for a folder without a repository too, one can come to be there.
        self.roots
            .root(cwd)
            .map_err(|error| Error::of_answer(&what(), error))?;
        if !is_in_repository(cwd)? {
            return Ok(Status::default());
        }
        match self.roots.ask(cwd, |_| self.known.of(cwd)) {
            Ok(known) => Ok(status(cwd, &known)),
            Err(error) => Err(Error::of_answer(&what(), error)),
        }
    }

    fn diff(&self, cwd: &Path, path: Option<&str>) -> Result<Patch, Error> {
        let request = ProxyRequest::GitPatch {
            path: path.map(|path| cwd.join(path)),
        };
        let answer = self.roots.ask(cwd, |root| match root.request(request)? {
            ProxyResponse::GitPatchResponse { patch } => Ok(patch),
            _ => Err(root::Error::Unexpected),
        });
        match answer {
            Ok(told) => Ok(patch(cwd, told)),
            Err(error) => {
                let of = path.unwrap_or("all changes");
                let what = format!("The diff of {of} cannot be read");
                Err(Error::of_answer(&what, error))
            }
        }
    }

    fn set_staged(
        &self,
        cwd: &Path,
        paths: &[String],
        is_staged: bool,
    ) -> Result<(), Error> {
        let paths = paths_in(cwd, paths);
        let request = ProxyRequest::GitStage { paths, is_staged };
        self.change(cwd, request, "The changes were not staged")
    }

    fn commit(&self, cwd: &Path, message: &str) -> Result<(), Error> {
        let message = message.trim().to_string();
        if message.is_empty() {
            return Err(Error::refused("A commit needs a message"));
        }
        let request = ProxyRequest::GitCommit { message };
        self.change(cwd, request, "The commit was not made")
    }

    fn throw_away(&self, cwd: &Path, paths: &[String]) -> Result<(), Error> {
        let paths = paths_in(cwd, paths);
        let request = ProxyRequest::GitThrowAway { paths };
        self.change(cwd, request, "The changes were not thrown away")
    }
}

/// The files as the proxy has them. A path can lead out of the folder, to the rest of the repository.
fn paths_in(cwd: &Path, paths: &[String]) -> Vec<PathBuf> {
    paths.iter().map(|path| cwd.join(path)).collect()
}

/// How long the first look of the proxy at a repository may take.
const LIMIT: Duration = Duration::from_secs(30);

/// The state of git in each folder, as its proxy has told it last.
#[derive(Clone, Default)]
struct Known(Arc<Mutex<HashMap<PathBuf, State>>>);

#[derive(Clone)]
struct State {
    told: Arc<Mutex<Option<DiffInfo>>>,
    /// Closed once the state is known, or its proxy has ended.
    is_told: Receiver<Infallible>,
    line: Line,
}

/// Hears the state of one folder.
struct Hears {
    all: Known,
    cwd: PathBuf,
    state: State,
    /// Dropped once the state is known, which wakes who waits for it.
    telling: Option<crossbeam_channel::Sender<Infallible>>,
    events: Sender<Changed>,
}

impl Known {
    fn hears(&self, cwd: &Path, line: &Line, events: Sender<Changed>) -> Hears {
        let (telling, is_told) = bounded(0);
        let state = State {
            told: Arc::default(),
            is_told,
            line: line.clone(),
        };
        self.0.lock().insert(cwd.to_path_buf(), state.clone());
        Hears {
            all: self.clone(),
            cwd: cwd.to_path_buf(),
            state,
            telling: Some(telling),
            events,
        }
    }

    /// The last known state. The first time waits until the proxy has looked at it, so the folder has
    /// to be in a repository: of another one the proxy says nothing.
    fn of(&self, cwd: &Path) -> Result<DiffInfo, root::Error> {
        let state = self.0.lock().get(cwd).cloned();
        let state = state.ok_or(root::Error::Ended)?;
        select! {
            recv(state.is_told) -> _ => {}
            default(LIMIT) => return Err(root::Error::Late(LIMIT)),
        }
        // A state that no thread keeps up to date is not told.
        if state.line.has_ended() {
            return Err(root::Error::Ended);
        }
        let told = state.told.lock().clone();
        told.ok_or(root::Error::Ended)
    }
}

impl Listener for Hears {
    fn hear(&mut self, message: &CoreNotification) {
        match message {
            CoreNotification::DiffInfo { diff } => {
                *self.state.told.lock() = Some(diff.clone());
                self.telling = None;
                self.events.send(&Changed::Status(self.cwd.clone()));
            }
            CoreNotification::PatchesChanged {} => {
                self.events.send(&Changed::Patches(self.cwd.clone()));
            }
            _ => {}
        }
    }
}

impl Drop for Hears {
    fn drop(&mut self) {
        let mut all = self.all.0.lock();
        // The folder can have another proxy by now.
        if all
            .get(&self.cwd)
            .is_some_and(|it| it.line.is_same(&self.state.line))
        {
            all.remove(&self.cwd);
        }
    }
}

/// Whether git knows `cwd`. The proxy asks the same way, and says nothing when the answer is no.
fn is_in_repository(cwd: &Path) -> Result<bool, Error> {
    let flags = RepositoryOpenFlags::CROSS_FS;
    match Repository::open_ext(cwd, flags, &[] as &[&Path]) {
        // A bare one has no files that could differ.
        Ok(repository) => Ok(repository.workdir().is_some()),
        Err(error) if error.code() == ErrorCode::NotFound => Ok(false),
        Err(error) => Err(Error::failed(
            format!("The repository of {} cannot be opened", cwd.display()),
            error,
        )),
    }
}

fn status(cwd: &Path, known: &DiffInfo) -> Status {
    let changes = known.diffs.iter().zip(&known.states);
    let changes = changes.filter_map(|(diff, state)| {
        let (old, kind) = match diff {
            FileDiff::Modified(_) => (None, ChangeKind::Modified),
            FileDiff::Added(_) => (None, ChangeKind::Added),
            FileDiff::Deleted(_) => (None, ChangeKind::Deleted),
            FileDiff::Renamed { old, .. } => (Some(old), ChangeKind::Renamed),
            FileDiff::Conflicted(_) => (None, ChangeKind::Conflicted),
        };
        let paths = (
            path_from(cwd, diff.path()),
            old.map(|old| path_from(cwd, old)),
        );
        let (Some(path), None | Some(Some(_))) = &paths else {
            tracing::warn!("{diff:?} is left out, its name is no text");
            return None;
        };
        Some(Change {
            path: path.clone(),
            old_path: paths.1.flatten(),
            kind,
            staged: match state.staged {
                told::Staged::No => Staged::No,
                told::Staged::Partly => Staged::Partly,
                told::Staged::Yes => Staged::Yes,
            },
            lines: state.lines.map(|lines| LineCounts {
                added: lines.added,
                removed: lines.removed,
            }),
        })
    });
    Status {
        branch: Some(known.head.clone()),
        is_detached: known.is_detached,
        operation: known.operation.map(|operation| match operation {
            told::Operation::Merge => Operation::Merge,
            told::Operation::Rebase => Operation::Rebase,
            told::Operation::CherryPick => Operation::CherryPick,
            told::Operation::Revert => Operation::Revert,
        }),
        changes: changes.collect(),
    }
}

fn patch(cwd: &Path, patch: told::Patch) -> Patch {
    // For the window a name that is no text is only one more thing to show.
    let from = |path: &Path| {
        path_from(cwd, path).unwrap_or_else(|| path.to_string_lossy().into_owned())
    };
    let files = patch.files.into_iter().map(|file| PatchFile {
        path: from(&file.path),
        name: file.name,
    });
    let left_out = patch.left_out.into_iter().map(|file| LeftOut {
        path: from(&file.path),
        reason: file.reason,
    });
    Patch {
        text: patch.text,
        files: files.collect(),
        left_out: left_out.collect(),
    }
}

/// The path of a file from `cwd`. A repository can begin above `cwd`, so that can lead through
/// `..`. `None` for a name that is no text.
fn path_from(cwd: &Path, path: &Path) -> Option<String> {
    let relative = cwd
        .ancestors()
        .enumerate()
        .find_map(|(up, above)| {
            let rest = path.strip_prefix(above).ok()?;
            let ups = std::iter::repeat_n("..", up);
            Some(ups.collect::<PathBuf>().join(rest))
        })
        .unwrap_or_else(|| path.to_path_buf());
    Some(relative.to_str()?.to_string())
}

#[cfg(test)]
mod tests {
    use rpc::source_control::ChangeState;

    use super::*;

    #[test]
    fn a_state_of_the_proxy_has_paths_from_the_folder() {
        let known = DiffInfo {
            head: "main".into(),
            diffs: vec![
                FileDiff::Modified("/repo/app/src/a.rs".into()),
                FileDiff::Added("/repo/README.md".into()),
                FileDiff::Renamed {
                    old: "/repo/app/old.rs".into(),
                    new: "/repo/lib/new.rs".into(),
                    edited: true,
                },
            ],
            states: vec![
                ChangeState {
                    staged: told::Staged::Partly,
                    lines: Some(told::LineCounts {
                        added: 1,
                        removed: 2,
                    }),
                },
                ChangeState::default(),
                ChangeState::default(),
            ],
            ..DiffInfo::default()
        };
        let status = status(Path::new("/repo/app"), &known);
        assert_eq!(status.branch.as_deref(), Some("main"));
        let changes = status.changes.iter();
        let changes =
            changes.map(|it| (it.path.as_str(), it.kind, it.old_path.as_deref()));
        assert_eq!(
            changes.collect::<Vec<_>>(),
            [
                ("src/a.rs", ChangeKind::Modified, None),
                ("../README.md", ChangeKind::Added, None),
                ("../lib/new.rs", ChangeKind::Renamed, Some("old.rs")),
            ]
        );
        let first = &status.changes[0];
        assert_eq!(first.staged, Staged::Partly);
        let lines = LineCounts {
            added: 1,
            removed: 2,
        };
        assert_eq!(first.lines, Some(lines));
        assert_eq!(status.changes[1].lines, None);
    }
}
