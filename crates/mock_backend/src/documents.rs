//! The copies of open documents, in memory. They follow the changes by the same rules as the proxy
//! does: what does not fit is refused and the whole text asked for.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use domain::{
    BackendEvent, CopyEnded, DocumentCopy, DocumentEdit, DocumentOrigin,
    DocumentText, EventSender, OpenedDocument,
};

/// The folder and the path from it.
type Key = (PathBuf, String);

struct Open {
    /// Another opening of the same file has another one.
    id: u64,
    text: DocumentText,
}

#[derive(Default)]
struct State {
    open: HashMap<Key, Open>,
    last_id: u64,
}

#[derive(Clone, Default)]
pub(crate) struct Documents(Arc<Mutex<State>>);

impl Documents {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn open(
        &self,
        cwd: &Path,
        path: &str,
        text: String,
        events: EventSender,
    ) -> OpenedDocument {
        let key = (cwd.to_path_buf(), path.to_string());
        let revision = 1;
        let mut state = self.state();
        state.last_id += 1;
        let id = state.last_id;
        let copy = DocumentText {
            text: text.clone(),
            revision,
        };
        state.open.insert(key.clone(), Open { id, text: copy });
        OpenedDocument {
            text,
            revision,
            origin: DocumentOrigin::new("the made-up world".to_string()),
            copy: Box::new(MockCopy {
                documents: self.clone(),
                key,
                id,
                events,
            }),
        }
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

    fn comes_from(&self, _: &DocumentOrigin) -> Result<(), CopyEnded> {
        self.update(|_| ())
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
