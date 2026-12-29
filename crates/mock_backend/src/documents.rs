//! The copies of open documents, in memory. They follow the changes by the same rules as the proxy
//! does: what does not fit is refused and the whole text asked for.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use domain::{
    Answer, BackendError, BackendEvent, CopyEnded, CopyError, DocumentCopy,
    DocumentEdit, DocumentOrigin, DocumentText, EventSender, LineChange, OnDisk,
    OpenedDocument, Result as BackendResult, Saved,
};

use crate::git::Tracked;

/// The folder and the path from it.
pub(crate) type Key = (PathBuf, String);

pub(crate) struct Open {
    /// Another opening of the same file has another one.
    id: u64,
    pub(crate) text: DocumentText,
    comes_from: DocumentOrigin,
}

/// What of the files is another than in the made-up world: `None` is one that was removed. Each
/// write has a number.
type Written = HashMap<Key, (u64, Option<String>)>;

#[derive(Default)]
pub(crate) struct State {
    pub(crate) open: HashMap<Key, Open>,
    written: Written,
    /// The files that git was asked of, in the order they came.
    pub(crate) git: Vec<Tracked>,
    last_id: u64,
    /// How the next save is to end, in place of what it would do.
    next_save: Option<Result<Saved, CopyError>>,
}

impl State {
    pub(crate) fn write(
        &mut self,
        key: &Key,
        text: Option<String>,
    ) -> DocumentOrigin {
        self.last_id += 1;
        self.written.insert(key.clone(), (self.last_id, text));
        self.origin(key)
    }

    /// The text on the disk, of a file that is known.
    pub(crate) fn now(&self, key: &Key) -> Option<String> {
        self.written.get(key)?.1.clone()
    }

    fn origin(&self, key: &Key) -> DocumentOrigin {
        let number = self.written.get(key).map_or(0, |(number, _)| *number);
        DocumentOrigin::new(format!("write {number}"))
    }
}

#[derive(Clone, Default)]
pub(crate) struct Documents(Arc<Mutex<State>>);

impl Documents {
    pub(crate) fn state(&self) -> MutexGuard<'_, State> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `text` is that of the file in the world.
    pub fn open(
        &self,
        cwd: &Path,
        path: &str,
        text: String,
        events: EventSender,
    ) -> BackendResult<OpenedDocument> {
        let key = (cwd.to_path_buf(), path.to_string());
        let mut state = self.state();
        let text = match state.written.get(&key) {
            Some((_, Some(written))) => written.clone(),
            Some((_, None)) => {
                return Err(BackendError::not_found(format!("The file {path}")));
            }
            None => {
                // Read again later, it has to be known.
                state.track(&key, Some(text.clone()));
                state.written.insert(key.clone(), (0, Some(text.clone())));
                text
            }
        };
        let origin = state.origin(&key);
        drop(state);
        let opened = DocumentText {
            text: text.clone(),
            revision: 1,
        };
        Ok(OpenedDocument {
            text,
            revision: 1,
            origin: origin.clone(),
            is_read_only: false,
            copy: self.reopen(cwd, path, opened, &origin, events),
        })
    }

    pub(crate) fn reopen(
        &self,
        cwd: &Path,
        path: &str,
        text: DocumentText,
        origin: &DocumentOrigin,
        events: EventSender,
    ) -> Box<dyn DocumentCopy> {
        let key = (cwd.to_path_buf(), path.to_string());
        let mut state = self.state();
        state.last_id += 1;
        let id = state.last_id;
        let open = Open {
            id,
            text,
            comes_from: origin.clone(),
        };
        state.open.insert(key.clone(), open);
        Box::new(MockCopy {
            documents: self.clone(),
            key,
            id,
            events,
        })
    }

    /// `committed` is the text in git, for a file that is not known yet.
    pub fn write(
        &self,
        cwd: &Path,
        path: &str,
        text: Option<&str>,
        committed: Option<String>,
    ) {
        let key = (cwd.to_path_buf(), path.to_string());
        let mut state = self.state();
        state.track(&key, committed);
        state.write(&key, text.map(str::to_string));
    }

    pub fn end_next_save(&self, end: Result<Saved, CopyError>) {
        self.state().next_save = Some(end);
    }

    /// The text of a file that was opened or written.
    pub fn on_disk(&self, cwd: &Path, path: &str) -> Option<String> {
        let key = (cwd.to_path_buf(), path.to_string());
        self.state().written.get(&key)?.1.clone()
    }

    pub fn text(&self, cwd: &Path, path: &str) -> Option<DocumentText> {
        let key = (cwd.to_path_buf(), path.to_string());
        Some(self.state().open.get(&key)?.text.clone())
    }
}

struct MockCopy {
    documents: Documents,
    key: Key,
    id: u64,
    events: EventSender,
}

impl MockCopy {
    fn update<T>(
        &self,
        act: impl FnOnce(&mut DocumentText) -> T,
    ) -> Result<T, CopyEnded> {
        let mut state = self.documents.state();
        match state.open.get_mut(&self.key).filter(|it| it.id == self.id) {
            Some(open) => Ok(act(&mut open.text)),
            None => Err(CopyEnded),
        }
    }
}

/// `None` when the edits were made for another text.
fn edited(mut text: String, edits: Vec<DocumentEdit>) -> Option<String> {
    for DocumentEdit {
        range,
        text: new,
        length_before,
    } in edits
    {
        // `get` is `None` for a range that cuts a character too.
        if text.len() != length_before || text.get(range.clone()).is_none() {
            return None;
        }
        text.replace_range(range, &new);
    }
    Some(text)
}

impl DocumentCopy for MockCopy {
    fn change(
        &self,
        edits: Vec<DocumentEdit>,
        revision: u64,
    ) -> Result<(), CopyEnded> {
        let follows = self.update(|copy| {
            let text = (copy.revision + 1 == revision)
                .then(|| edited(copy.text.clone(), edits))
                .flatten();
            let follows = text.is_some();
            if let Some(text) = text {
                *copy = DocumentText { text, revision };
            }
            follows
        })?;
        if !follows {
            let (cwd, path) = self.key.clone();
            self.events
                .send(&BackendEvent::DocumentOutOfStep { cwd, path });
        }
        Ok(())
    }

    fn replace(&self, text: String, revision: u64) -> Result<(), CopyEnded> {
        self.update(|copy| *copy = DocumentText { text, revision })
    }

    fn comes_from(&self, origin: &DocumentOrigin) -> Result<(), CopyEnded> {
        let mut state = self.documents.state();
        match state.open.get_mut(&self.key).filter(|it| it.id == self.id) {
            Some(open) => open.comes_from = origin.clone(),
            None => return Err(CopyEnded),
        }
        Ok(())
    }

    fn took_disk_text(&self) -> Result<(), CopyEnded> {
        self.update(|_| ())
    }

    fn save(&self, revision: u64) -> Result<Answer<Saved>, CopyEnded> {
        let mut state = self.documents.state();
        let disk = state.origin(&self.key);
        let is_gone = matches!(state.written.get(&self.key), Some((_, None)));
        let forced = state.next_save.take();
        let open = state.open.get(&self.key).filter(|it| it.id == self.id);
        let open = open.ok_or(CopyEnded)?;
        let end = if let Some(forced) = forced {
            forced
        } else if open.text.revision != revision {
            Err(CopyError::OutOfStep)
        } else if open.comes_from != disk && !is_gone {
            Ok(Saved::Refused)
        } else {
            let text = open.text.text.clone();
            let origin = state.write(&self.key, Some(text));
            if let Some(open) = state.open.get_mut(&self.key) {
                open.comes_from = origin.clone();
            }
            Ok(Saved::Written(origin))
        };
        drop(state);
        if matches!(end, Ok(Saved::Written(_))) {
            let cwd = self.key.0.clone();
            self.events
                .send(&BackendEvent::GitChanged { cwd: cwd.clone() });
            self.events.send(&BackendEvent::PatchesChanged { cwd });
        }
        Ok(Box::new(move || end))
    }

    fn changes(&self) -> Result<Answer<Option<Vec<LineChange>>>, CopyEnded> {
        let text = self.update(|copy| copy.text.clone())?;
        let changes = self.documents.lines_against_head(&self.key, &text);
        Ok(Box::new(move || Ok(Some(changes))))
    }

    fn read_disk(&self) -> Result<Answer<OnDisk>, CopyEnded> {
        self.update(|_| ())?;
        let state = self.documents.state();
        let on_disk = match state.written.get(&self.key) {
            Some((_, Some(text))) => OnDisk::Text {
                text: text.clone(),
                origin: state.origin(&self.key),
                is_read_only: false,
            },
            _ => OnDisk::NoFile,
        };
        Ok(Box::new(move || Ok(on_disk)))
    }
}

impl Drop for MockCopy {
    fn drop(&mut self) {
        let mut state = self.documents.state();
        if state.open.get(&self.key).is_some_and(|it| it.id == self.id) {
            state.open.remove(&self.key);
        }
    }
}
