//! The texts of the open files, for those who have to see what is written and not saved yet.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use floem_rope::Rope;
use parking_lot::Mutex;

/// The open files with their texts of now. A copy has the same ones.
///
/// Who has a file open tells its text by an [`OpenFile`], who reads files asks for [`Self::text`] before
/// the disk. A path with `..` in it is the same one as without.
#[derive(Clone, Default)]
pub struct OpenFiles(Arc<Mutex<Shared>>);

#[derive(Default)]
struct Shared {
    /// The one whose text is the newest is the last. A file can be open in more folders at once.
    texts: HashMap<PathBuf, Vec<(u64, Rope)>>,
    last: u64,
}

impl OpenFiles {
    /// The file is open with this text until what is returned is dropped.
    pub fn open(&self, path: &Path, text: Rope) -> OpenFile {
        let path = fs::plain(path);
        let mut shared = self.0.lock();
        shared.last += 1;
        let id = shared.last;
        shared
            .texts
            .entry(path.clone())
            .or_default()
            .push((id, text));
        OpenFile {
            files: self.clone(),
            path,
            id,
        }
    }

    /// The text of the file, `None` when it is not open. Of one that is open more than once it is the
    /// text that was told last.
    #[must_use]
    pub fn text(&self, path: &Path) -> Option<Rope> {
        let path = fs::plain(path);
        let shared = self.0.lock();
        let (_, text) = shared.texts.get(&path)?.last()?;
        Some(text.clone())
    }
}

/// Without the paths, of which there can be many.
impl fmt::Debug for OpenFiles {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("OpenFiles").finish_non_exhaustive()
    }
}

/// One opening of a file, which ends when this is dropped.
#[derive(Debug)]
#[must_use = "its drop closes the file"]
pub struct OpenFile {
    files: OpenFiles,
    path: PathBuf,
    id: u64,
}

impl OpenFile {
    /// The file has this text now.
    pub fn set(&self, text: Rope) {
        let mut shared = self.files.0.lock();
        let texts = shared.texts.entry(self.path.clone()).or_default();
        texts.retain(|(id, _)| *id != self.id);
        texts.push((self.id, text));
    }
}

impl Drop for OpenFile {
    fn drop(&mut self) {
        let mut shared = self.files.0.lock();
        if let Some(texts) = shared.texts.get_mut(&self.path) {
            texts.retain(|(id, _)| *id != self.id);
            if texts.is_empty() {
                shared.texts.remove(&self.path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_has_the_text_told_last_until_all_have_closed_it() {
        let files = OpenFiles::default();
        let path = Path::new("/a/b.txt");
        let text = || files.text(path).map(|it| it.to_string());
        assert_eq!(text(), None);

        let first = files.clone().open(path, Rope::from("one"));
        assert_eq!(text().as_deref(), Some("one"));
        first.set(Rope::from("two"));
        assert_eq!(text().as_deref(), Some("two"));

        // The same file by way of another folder.
        let second = files.open(Path::new("/a/c/../b.txt"), Rope::from("other"));
        assert_eq!(text().as_deref(), Some("other"));
        first.set(Rope::from("three"));
        assert_eq!(text().as_deref(), Some("three"));
        drop(first);
        assert_eq!(text().as_deref(), Some("other"));
        assert_eq!(files.text(Path::new("/a/c.txt")).map(drop), None);
        drop(second);
        assert_eq!(text(), None);
        assert!(files.0.lock().texts.is_empty());
    }
}
