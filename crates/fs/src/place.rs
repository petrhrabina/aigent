//! The same place under one name.

use std::path::{Component, Path, PathBuf};

/// The path without `.` and `..`, by the names alone.
#[must_use]
pub fn plain(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match (part, plain.components().next_back()) {
            (Component::CurDir, _)
            | (Component::ParentDir, Some(Component::RootDir)) => {}
            (Component::ParentDir, Some(Component::Normal(_))) => {
                plain.pop();
            }
            // A `..` with no name before it stays too, it leads out of where the path starts.
            _ => plain.push(part),
        }
    }
    plain
}

/// Where the links in `path` lead, as far as it is there.
#[must_use]
pub fn without_links(path: &Path) -> PathBuf {
    for beginning in path.ancestors() {
        if let (Ok(mut real), Ok(rest)) =
            (crate::canonicalize(beginning), path.strip_prefix(beginning))
        {
            // Name by name: an empty rest, joined as a whole, would add a separator.
            real.extend(rest);
            return real;
        }
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text of the path, as two paths are equal even when one of them ends in a separator.
    fn text(path: &Path) -> &str {
        path.to_str().unwrap()
    }

    #[test]
    fn dots_are_resolved_by_the_names() {
        for (path, expected) in [
            ("/a/b", "/a/b"),
            ("/a/./b/", "/a/b"),
            ("./a", "a"),
            ("/a/b/../c", "/a/c"),
            ("/a/b/../../c", "/c"),
            ("a/..", ""),
            ("", ""),
        ] {
            assert_eq!(text(&plain(Path::new(path))), expected, "{path}");
        }
    }

    #[test]
    fn nothing_is_above_the_root() {
        for (path, expected) in [("/..", "/"), ("/../a", "/a"), ("/a/../../b", "/b")]
        {
            assert_eq!(text(&plain(Path::new(path))), expected, "{path}");
        }
    }

    #[test]
    fn a_relative_path_can_lead_above_its_start() {
        for (path, expected) in [
            ("../a", "../a"),
            ("../../a", "../../a"),
            ("a/../../b", "../b"),
            ("../a/..", ".."),
        ] {
            assert_eq!(text(&plain(Path::new(path))), expected, "{path}");
        }
    }

    #[test]
    fn links_are_followed_as_far_as_the_path_is_there() {
        let held = tempfile::tempdir().unwrap();
        let root = crate::canonicalize(held.path()).unwrap();
        let (folder, link) = (root.join("folder"), root.join("link"));
        crate::create_dir(&folder).unwrap();
        crate::write(folder.join("a.txt"), "").unwrap();
        crate::symlink(&folder, &link).unwrap();

        for (path, expected) in [
            ("link", "folder"),
            ("link/a.txt", "folder/a.txt"),
            ("link/new.txt", "folder/new.txt"),
            ("link/new/../deep/b.txt", "folder/new/../deep/b.txt"),
            ("gone/b.txt", "gone/b.txt"),
        ] {
            let real = without_links(&root.join(path));
            assert_eq!(text(&real), text(&root.join(expected)), "{path}");
        }
    }

    #[test]
    fn a_relative_path_that_is_not_there_stays() {
        let path = Path::new("not-here/a.txt");
        assert_eq!(without_links(path), path);
    }
}
