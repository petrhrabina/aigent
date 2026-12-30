//! What the user leaves out of the lists of files.

use std::path::Path;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// What the user wants to see in no list of files.
#[derive(Clone, Debug)]
pub struct LeftOut(Gitignore);

impl LeftOut {
    /// The patterns are as in a `.gitignore` in the folder. One that is none is left out of them.
    #[must_use]
    pub fn new(folder: &Path, patterns: &[String]) -> Self {
        let mut rules = GitignoreBuilder::new(folder);
        for pattern in patterns {
            if let Err(err) = rules.add_line(None, pattern) {
                tracing::warn!(
                    "a pattern of files that are left out is wrong: {err:#}"
                );
            }
        }
        Self(rules.build().unwrap_or_else(|err| {
            tracing::warn!("no files of {folder:?} are left out: {err:#}");
            Gitignore::empty()
        }))
    }

    /// Whether the path itself is matched. What is in a folder that is left out is not looked at.
    #[must_use]
    pub fn has(&self, path: &Path, is_folder: bool) -> bool {
        self.0.matched(path, is_folder).is_ignore()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_patterns_hold_from_the_folder() {
        let folder = Path::new("/a");
        let patterns = ["a[", "out/", "/top.txt"].map(ToString::to_string);
        let rules = LeftOut::new(folder, &patterns);
        let out = folder.join("docs/out");
        assert!(rules.has(&out, true) && !rules.has(&out, false));
        assert!(rules.has(&folder.join("top.txt"), false));
        assert!(!rules.has(&folder.join("docs/top.txt"), false));
        // The pattern that is none matches nothing and does not take the others with it.
        assert!(!rules.has(&folder.join("a["), false));
    }
}
