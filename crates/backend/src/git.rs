//! git by the proxy as the domain has it: the state, the patches and the changes of the repository.

use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};

use domain::{
    BackendError, Change, ChangeKind, ErrorKind, GitStatus, LeftOut, LineCounts,
    Operation, Patch, PatchFile, Result, Staged,
};
use git2::{ErrorCode, Repository, RepositoryOpenFlags};
use rpc::{
    RpcError,
    source_control::{self as told, DiffInfo, FileDiff},
};

use crate::handle::NoAnswer;

/// Whether git knows `cwd`. The proxy asks the same way, and says nothing when the answer is no.
pub(crate) fn is_in_repository(cwd: &Path) -> Result<bool> {
    let flags = RepositoryOpenFlags::CROSS_FS;
    match Repository::open_ext(cwd, flags, &[] as &[&Path]) {
        // A bare one has no files that could differ.
        Ok(repository) => Ok(repository.workdir().is_some()),
        Err(error) if error.code() == ErrorCode::NotFound => Ok(false),
        Err(error) => Err(BackendError::failed(
            format!("The repository of {} cannot be opened", cwd.display()),
            error,
        )),
    }
}

pub(crate) fn status(cwd: &Path, known: &DiffInfo) -> GitStatus {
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
    GitStatus {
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

pub(crate) fn patch(cwd: &Path, patch: told::Patch) -> Patch {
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

/// All that git and the hooks have written before the end.
#[derive(Debug)]
struct Said(String);

impl fmt::Display for Said {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Error for Said {}

/// Why git was not changed. git says the reason last, the lines before it are in the cause.
pub(crate) fn not_changed(what: &str, error: NoAnswer) -> BackendError {
    match error {
        NoAnswer::Refused(error) if error.code == RpcError::REFUSED_BY_GIT => {
            let lines = error.message.lines().map(str::trim);
            let mut lines = lines.filter(|line| !line.is_empty());
            let last = lines.next_back().unwrap_or(what).to_string();
            if lines.next().is_none() {
                return BackendError::refused(last);
            }
            let mut refused = BackendError::failed(last, Said(error.message));
            refused.kind = ErrorKind::Refused;
            refused
        }
        error => BackendError::failed(what, error),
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

    #[test]
    fn the_reason_of_git_is_its_last_line_and_the_rest_the_cause() {
        let refused = |message: &str| {
            let error = RpcError {
                code: RpcError::REFUSED_BY_GIT,
                message: message.to_string(),
            };
            let error = not_changed("No commit", NoAnswer::Refused(error));
            (error.kind, error.message.clone(), error.causes())
        };
        let kind = ErrorKind::Refused;
        assert_eq!(refused("one\n"), (kind, "one".into(), vec![]));
        let all = "test a\ntest b failed\n\n";
        let expected = (kind, "test b failed".into(), vec![all.to_string()]);
        assert_eq!(refused(all), expected);
        assert_eq!(refused(""), (kind, "No commit".into(), vec![]));
    }
}
