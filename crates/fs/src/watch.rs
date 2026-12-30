use std::io;
use std::path::{Path, PathBuf};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// How much of a folder is watched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    /// What is right in it.
    Files,
    /// The folders in it too, however deep.
    All,
}

/// Folders that are watched until this is dropped.
#[derive(Debug)]
pub struct Watch(
    #[expect(dead_code, reason = "its drop ends the watch")] RecommendedWatcher,
);

/// Calls `changed` with the paths that have changed in the folders, on a thread of the system. No path means
/// that some changes were missed, so anything can be another. The paths have no links in them.
///
/// # Errors
///
/// Fails when a folder is not there or the system watches no more of them.
pub fn watch<'a>(
    folders: impl IntoIterator<Item = &'a Path>,
    depth: Depth,
    changed: impl Fn(Vec<PathBuf>) + Send + 'static,
) -> io::Result<Watch> {
    let mode = match depth {
        Depth::Files => RecursiveMode::NonRecursive,
        Depth::All => RecursiveMode::Recursive,
    };
    let heard = move |event: notify::Result<Event>| match event {
        Ok(event) if matches!(event.kind, EventKind::Access(_)) => {}
        Ok(event) => changed(event.paths),
        Err(error) => {
            tracing::warn!(%error, "a change of files may be missed");
            changed(Vec::new());
        }
    };
    let mut watcher =
        notify::recommended_watcher(heard).map_err(io::Error::other)?;
    for folder in folders {
        watcher.watch(folder, mode).map_err(io::Error::other)?;
    }
    Ok(Watch(watcher))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use super::*;

    /// Far more than the system takes.
    const LIMIT: Duration = Duration::from_secs(20);

    #[test]
    fn a_change_is_told_as_deep_as_it_was_asked_for() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().canonicalize().unwrap();
        let inner = folder.join("inner");
        crate::create_dir(&inner).unwrap();
        let start = |depth| {
            let (sender, told) = mpsc::channel();
            let watch = watch([folder.as_path()], depth, move |paths| {
                sender.send(paths).unwrap();
            });
            (watch.unwrap(), told)
        };
        let waits = |told: &mpsc::Receiver<Vec<PathBuf>>, path: &Path| {
            let end = Instant::now() + LIMIT;
            while !told
                .recv_timeout(end - Instant::now())
                .unwrap()
                .contains(&path.to_path_buf())
            {}
        };
        let (_all, of_all) = start(Depth::All);
        let (_files, of_files) = start(Depth::Files);
        let (deep, near) = (inner.join("a"), folder.join("b"));
        crate::write(&deep, "1").unwrap();
        waits(&of_all, &deep);
        crate::write(&near, "1").unwrap();
        waits(&of_all, &near);
        waits(&of_files, &near);

        watch([folder.join("gone").as_path()], Depth::Files, |_| {}).unwrap_err();
    }
}
