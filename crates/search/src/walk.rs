//! The files under a folder.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use fs::LeftOut;
use ignore::{DirEntry, WalkBuilder};

/// The files under the folder in the order of their names, without those that git ignores. The
/// hidden ones are there, projects have their settings in them.
pub(crate) fn files(
    folder: &Path,
    left_out: &[String],
) -> impl Iterator<Item = PathBuf> + use<> {
    entries(folder, left_out, None)
        .filter_map(walked)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .map(DirEntry::into_path)
}

/// The files and the folders, without the files that have more bytes than `largest`.
pub(crate) fn entries(
    folder: &Path,
    left_out: &[String],
    largest: Option<u64>,
) -> ignore::Walk {
    // The rules above the folder hold when it is a part of a repository. Elsewhere they are of
    // something else: a `.gitignore` of the home folder can leave out all that is in it.
    let is_in_repository = folder.ancestors().any(|it| it.join(".git").exists());
    let mut walk = WalkBuilder::new(folder);
    walk.hidden(false)
        .parents(is_in_repository)
        .require_git(false)
        .sort_by_file_name(Ord::cmp);
    let left_out = LeftOut::new(folder, left_out);
    walk.filter_entry(move |entry| {
        let is_folder = entry.file_type().is_some_and(|kind| kind.is_dir());
        if entry.depth() == 0 {
            return true;
        }
        // The walk has a limit of its own, but with that it asks nobody else about a file.
        let is_large = |most| entry.metadata().is_ok_and(|it| it.len() > most);
        let is_large = !is_folder && largest.is_some_and(is_large);
        !is_large && !left_out.has(entry.path(), is_folder)
    });
    walk.build()
}

/// The entry of a walk through folders, or `None` with the error logged for one that could not
/// be read. One that is just gone is no fault.
pub(crate) fn walked(entry: Result<DirEntry, ignore::Error>) -> Option<DirEntry> {
    entry
        .inspect_err(|error| {
            if is_gone(error) {
                tracing::debug!("a path is left out of the walk: {error:#}");
            } else {
                tracing::warn!("a path is left out of the walk: {error:#}");
            }
        })
        .ok()
}

fn is_gone(error: &ignore::Error) -> bool {
    error
        .io_error()
        .is_some_and(|error| error.kind() == ErrorKind::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_that_goes_before_it_is_walked_is_no_fault() {
        let folder = tempfile::tempdir().unwrap();
        let gone = folder.path().join("gone.txt");
        let walk: Vec<_> = ignore::Walk::new(&gone).collect();
        assert!(
            matches!(&walk[..], [Err(error)] if is_gone(error)),
            "{walk:?}"
        );
        assert_eq!(files(&gone, &[]).count(), 0);
    }
}
