//! The copies of open documents, in memory. They follow the changes by the same rules as the real ones
//! do: what does not fit is refused and the whole text asked for.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use document::{
    Answer, CopyError, DocumentCopy, DocumentEdit, DocumentOrigin, DocumentText,
    Error, FileId, News, OnDisk, OpenedDocument, Saved,
};
use git::{Change, Changed, LineChange, Patch, PatchFile};
use lsp::{CopyEnded, LanguageServers};
use transcript::FileEdit;

use crate::tracked::{Key, Text, Tracked, line_changes};

struct Open {
    /// Another opening of the same file has another one.
    id: u64,
    text: DocumentText,
    comes_from: DocumentOrigin,
}

/// What of the files is another than in the made-up world: `None` is one that was removed. Each
/// write has a number.
type Written = HashMap<Key, (u64, Option<String>)>;

#[derive(Default)]
struct State {
    open: HashMap<Key, Open>,
    written: Written,
    /// The files that git was asked of, in the order they came.
    git: Vec<Tracked>,
    last_id: u64,
    /// How the next save is to end, in place of what it would do.
    next_save: Option<Result<Saved, CopyError>>,
    /// The language server does not answer how a text is to be formatted.
    never_formats: bool,
    /// How many times the language servers were asked what they can do.
    greetings: usize,
    /// How many times a diff was read.
    patches: usize,
}

impl State {
    fn write(&mut self, key: &Key, text: Option<String>) -> DocumentOrigin {
        self.last_id += 1;
        self.written.insert(key.clone(), (self.last_id, text));
        self.origin(key)
    }

    /// The text on the disk, of a file that is known.
    fn now(&self, key: &Key) -> Option<String> {
        self.written.get(key)?.1.clone()
    }

    fn origin(&self, key: &Key) -> DocumentOrigin {
        let number = self.written.get(key).map_or(0, |(number, _)| *number);
        DocumentOrigin::new(format!("write {number}"))
    }
}

#[derive(Clone, Default)]
pub(crate) struct Documents {
    state: Arc<Mutex<State>>,
    /// Tells of the changes in git.
    pub(crate) changed: events::Sender<Changed>,
}

impl Documents {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn greet(&self) {
        self.state().greetings += 1;
    }

    pub(crate) fn patches(&self) -> usize {
        self.state().patches
    }

    pub(crate) fn greetings(&self) -> usize {
        self.state().greetings
    }

    /// `text` is that of the file in the world.
    pub fn open(
        &self,
        cwd: &Path,
        path: &str,
        text: String,
        say: events::Sender<News>,
    ) -> Result<OpenedDocument, Error> {
        let key = (cwd.to_path_buf(), path.to_string());
        let mut state = self.state();
        let text = match state.written.get(&key) {
            Some((_, Some(written))) => written.clone(),
            Some((_, None)) => {
                return Err(Error::NotFound(path.to_string()));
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
            copy: self.reopen(cwd, path, opened, &origin, say),
        })
    }

    pub(crate) fn reopen(
        &self,
        cwd: &Path,
        path: &str,
        text: DocumentText,
        origin: &DocumentOrigin,
        say: events::Sender<News>,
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
            say,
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

    pub(crate) fn never_format(&self) {
        self.state().never_formats = true;
    }

    pub(crate) fn never_formats(&self) -> bool {
        self.state().never_formats
    }

    /// The text of a file that was opened or written.
    pub fn on_disk(&self, cwd: &Path, path: &str) -> Option<String> {
        let key = (cwd.to_path_buf(), path.to_string());
        self.state().written.get(&key)?.1.clone()
    }

    /// The files that a language server sees: their paths, the numbers of the open texts and the
    /// texts, by the paths.
    pub(crate) fn texts(&self, cwd: &Path) -> Vec<(String, Option<u64>, String)> {
        let state = self.state();
        let on_disk = state.written.iter().filter(|(key, _)| {
            key.0 == cwd && serves(&key.1) && !state.open.contains_key(key)
        });
        let on_disk = on_disk.filter_map(|(key, (_, text))| {
            Some((key.1.clone(), None, text.clone()?))
        });
        let open = state.open.iter();
        let open = open.filter(|(key, _)| key.0 == cwd && serves(&key.1));
        let open = open.map(|(key, it)| {
            (key.1.clone(), Some(it.text.revision), it.text.text.clone())
        });
        let mut all: Vec<_> = on_disk.chain(open).collect();
        all.sort();
        all
    }

    pub fn text(&self, cwd: &Path, path: &str) -> Option<DocumentText> {
        let key = (cwd.to_path_buf(), path.to_string());
        Some(self.state().open.get(&key)?.text.clone())
    }
}

/// The patch of an edit of Claude, from the texts in the conversation.
pub(crate) fn patch_of_edit(
    path: &str,
    edit: &FileEdit,
    is_there: bool,
) -> Result<Patch, transcript::Error> {
    let Some(texts) = &edit.texts else {
        return Err(transcript::Error::NoTexts);
    };
    let name = path.trim_start_matches('/');
    let file = Tracked {
        key: (PathBuf::new(), name.to_string()),
        head: (!edit.is_new).then(|| texts.before.to_string()),
        index: None,
    };
    let there = is_there.then(|| PatchFile {
        name: name.to_string(),
        path: path.to_string(),
    });
    Ok(Patch {
        text: file.patch(&Some(texts.after.to_string())),
        files: there.into_iter().collect(),
        left_out: Vec::new(),
    })
}

// What git says of the files.

impl State {
    /// Remembers what was committed of the file, unless it is known.
    fn track(&mut self, key: &Key, head: Text) {
        if !self.git.iter().any(|it| it.key == *key) {
            self.git.push(Tracked {
                key: key.clone(),
                head,
                index: None,
            });
        }
    }

    fn tracked(
        &mut self,
        cwd: &Path,
        path: &str,
    ) -> Result<&mut Tracked, git::Error> {
        let mut all = self.git.iter_mut();
        all.find(|it| it.key.0 == cwd && it.key.1 == path)
            .ok_or_else(|| git::Error::refused(format!("{path} is not changed")))
    }
}

impl Documents {
    pub fn changes(&self, cwd: &Path) -> Vec<Change> {
        let state = self.state();
        let tracked = state.git.iter().filter(|it| it.key.0 == cwd);
        tracked
            .filter_map(|it| it.change(&state.now(&it.key)))
            .collect()
    }

    /// The texts that are open go before those of the disk.
    pub fn patch(&self, cwd: &Path, path: Option<&str>) -> Patch {
        self.state().patches += 1;
        let state = self.state();
        let mut all = Patch::default();
        let tracked = state.git.iter().filter(|it| it.key.0 == cwd);
        for file in tracked.filter(|it| path.is_none_or(|path| path == it.key.1)) {
            let now = state.now(&file.key).map(|on_disk| {
                let open = state.open.get(&file.key);
                open.map_or(on_disk, |open| open.text.text.clone())
            });
            let text = file.patch(&now);
            if text.is_empty() {
                continue;
            }
            all.text.push_str(&text);
            all.files.push(PatchFile {
                name: file.key.1.clone(),
                path: file.key.1.clone(),
            });
        }
        all
    }

    /// Nothing for a file that was not committed, it is all new.
    pub(crate) fn lines_against_head(
        &self,
        key: &Key,
        text: &str,
    ) -> Vec<LineChange> {
        let state = self.state();
        let file = state.git.iter().find(|it| it.key == *key);
        match file {
            Some(Tracked { head: Some(_), .. }) => {}
            _ => return Vec::new(),
        }
        let head = file.and_then(|it| it.head.clone());
        line_changes(&head, &Some(text.to_string()))
    }

    pub fn stage(
        &self,
        cwd: &Path,
        paths: &[String],
        is_staged: bool,
    ) -> Result<(), git::Error> {
        let mut state = self.state();
        for path in paths {
            let now = state.now(&(cwd.to_path_buf(), path.clone()));
            let file = state.tracked(cwd, path)?;
            file.index = is_staged.then_some(now);
        }
        Ok(())
    }

    pub fn commit(&self, cwd: &Path) -> Result<(), git::Error> {
        let mut state = self.state();
        let files = state.git.iter_mut().filter(|it| it.key.0 == cwd);
        let mut is_empty = true;
        for file in files {
            if let Some(index) = file.index.take() {
                file.head = index;
                is_empty = false;
            }
        }
        if is_empty {
            Err(git::Error::refused("Nothing is staged for the commit"))
        } else {
            Ok(())
        }
    }

    /// The caller tells the open documents of it.
    pub fn throw_away(
        &self,
        cwd: &Path,
        paths: &[String],
    ) -> Result<(), git::Error> {
        let mut state = self.state();
        for path in paths {
            let file = state.tracked(cwd, path)?;
            file.index = None;
            let head = file.head.clone();
            state.write(&(cwd.to_path_buf(), path.clone()), head);
        }
        Ok(())
    }
}

/// Whether the made-up language server knows the file.
pub(crate) fn serves(path: &str) -> bool {
    [".rs", ".ts", ".tsx"].iter().any(|it| path.ends_with(it))
}

pub(crate) struct MockCopy {
    pub(crate) documents: Documents,
    pub(crate) key: Key,
    id: u64,
    say: events::Sender<News>,
}

impl MockCopy {
    pub(crate) fn update<T>(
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
            self.say.send(&News::OutOfStep(FileId { cwd, path }));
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
            self.documents.changed.send(&Changed::Status(cwd.clone()));
            self.documents.changed.send(&Changed::Patches(cwd));
        }
        Ok(Box::new(move || end))
    }

    fn changes(&self) -> Result<Answer<Option<Vec<LineChange>>>, CopyEnded> {
        let text = self.update(|copy| copy.text.clone())?;
        let changes = self.documents.lines_against_head(&self.key, &text);
        Ok(Box::new(move || Ok(Some(changes))))
    }

    fn servers(&self) -> &dyn LanguageServers {
        self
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
