//! The state of git by the proxy as the domain has it.

use std::path::{Path, PathBuf};

use domain::{BackendError, Change, ChangeKind, GitStatus, Result};
use git2::{ErrorCode, Repository, RepositoryOpenFlags};
use rpc::source_control::{DiffInfo, FileDiff};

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

/// The proxy knows neither what is staged nor the lines of each file.
pub(crate) fn status(cwd: &Path, known: &DiffInfo) -> GitStatus {
    let changes = known.diffs.iter().flat_map(|diff| match diff {
        FileDiff::Modified(path) => vec![(path, ChangeKind::Modified)],
        FileDiff::Added(path) => vec![(path, ChangeKind::Added)],
        FileDiff::Deleted(path) => vec![(path, ChangeKind::Deleted)],
        FileDiff::Renamed { old, new, .. } => {
            vec![(old, ChangeKind::Deleted), (new, ChangeKind::Added)]
        }
    });
    let changes = changes.filter_map(|(path, kind)| {
        let Some(path) = path_from(cwd, path) else {
            tracing::warn!("a change is left out, the name of {path:?} is no text");
            return None;
        };
        Some(Change {
            path,
            kind,
            staged: None,
            lines: None,
        })
    });
    GitStatus {
        branch: Some(known.head.clone()),
        changes: changes.collect(),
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
            ..DiffInfo::default()
        };
        let status = status(Path::new("/repo/app"), &known);
        assert_eq!(status.branch.as_deref(), Some("main"));
        let changes = status.changes.iter().map(|it| (it.path.as_str(), it.kind));
        assert_eq!(
            changes.collect::<Vec<_>>(),
            [
                ("src/a.rs", ChangeKind::Modified),
                ("../README.md", ChangeKind::Added),
                ("old.rs", ChangeKind::Deleted),
                ("../lib/new.rs", ChangeKind::Added),
            ]
        );
        // What the proxy does not say is not made up.
        assert!(
            status
                .changes
                .iter()
                .all(|it| it.staged.is_none() && it.lines.is_none())
        );
    }
}
