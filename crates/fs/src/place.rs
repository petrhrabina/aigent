//! The same place under one name.

use std::path::{Component, Path, PathBuf};

/// The path without `.` and `..`, by the names alone.
#[must_use]
pub fn plain(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                plain.pop();
            }
            Component::CurDir => {}
            part => plain.push(part),
        }
    }
    plain
}

/// Where the links in `path` lead, as far as it is there.
#[must_use]
pub fn without_links(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|above| {
            let rest = path.strip_prefix(above).ok()?;
            let above = above.canonicalize().ok()?;
            // Joined with nothing, the path of a file would end in a slash.
            Some(above.join(rest).components().collect())
        })
        .unwrap_or_else(|| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_has_one_name() {
        assert_eq!(plain(Path::new("/a/./b/../c")), Path::new("/a/c"));
        let folder = tempfile::tempdir().unwrap();
        let real = folder.path().canonicalize().unwrap().join("real");
        crate::create_dir(&real).unwrap();
        let link = folder.path().join("link");
        crate::symlink(&real, &link).unwrap();
        assert_eq!(without_links(&link), real);
        assert_eq!(without_links(&link.join("no/a")), real.join("no/a"));
    }
}
