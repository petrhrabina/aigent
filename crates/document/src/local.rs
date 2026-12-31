//! The copies of the open documents: each has its text at once, and a thread of its own that saves it.
//!
//! ```text
//!  change ─┬─▶ the text for who reads files and is asked for by `text`, at once
//!          └─▶ the queue of the file ─▶ its thread ─┬─▶ the language servers
//!  save, read_disk ─▶ the same queue                └─▶ the disk ─▶ the answer
//! ```

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use buffer::disk::DiskStamp;
use buffer::{Buffer, BufferId, CannotOpen, OpenFiles, OutOfStep, Text};
use events::Sender;
use floem_rope::{Rope, RopeDelta};
use fs::{OpenOptions, Watches};
use futures::channel::mpsc::UnboundedReceiver;
use git::{LineChange, LocalRepositories};
use grammars::{Grammars, NoGrammar};
use language::{Grammar, Language};
use lsp::{CopyEnded, LanguageServers, LocalQuestions};
use parking_lot::Mutex;
use root::{Line, Roots, Use};

use crate::file::{File, Told};
use crate::openings::Openings;
use crate::queue::{Job, NoAnswer, Queue};
use crate::{
    Answer, Copies, CopyError, DocumentCopy, DocumentEdit, DocumentOrigin,
    DocumentText, Error, FileId, News, OnDisk, OpenedDocument, Saved,
};

/// The copies of the open documents, each with a thread that reads and saves its file.
pub struct LocalCopies {
    /// Only for the language servers, which run in the proxy of each folder.
    roots: Roots,
    openings: Openings,
    /// The texts for all who read files.
    open_files: OpenFiles,
    /// The texts with their numbers, for [`Copies::text`].
    texts: Mutex<HashMap<FileId, Weak<Mutex<Text>>>>,
    news: Sender<News>,
    /// `None` compares nothing with the last commit.
    repositories: Option<Arc<LocalRepositories>>,
    /// Without it only the languages that are compiled in the kit have colours.
    grammars: Option<Arc<Grammars>>,
}

impl LocalCopies {
    /// Hears of the changes of the files by `watches`, and keeps the texts in `open_files` for who has to
    /// see what is not saved. It has no repositories and no grammars.
    #[must_use]
    pub fn new(roots: Roots, watches: Watches, open_files: OpenFiles) -> Self {
        Self {
            roots,
            openings: Openings::new(watches),
            open_files,
            texts: Mutex::default(),
            news: Sender::default(),
            repositories: None,
            grammars: None,
        }
    }

    /// With the repositories that say which lines the last commit does not have. They have to see the
    /// same open files.
    #[must_use]
    pub fn with_repositories(self, repositories: Arc<LocalRepositories>) -> Self {
        Self {
            repositories: Some(repositories),
            ..self
        }
    }

    /// With the grammars that are not compiled in the kit, which come from the network.
    #[must_use]
    pub fn with_grammars(self, grammars: Arc<Grammars>) -> Self {
        Self {
            grammars: Some(grammars),
            ..self
        }
    }

    /// The way to the language servers of the folder.
    fn servers_of(&self, cwd: &Path) -> Result<(Line, Use), root::Error> {
        self.roots.ask(cwd, |root| {
            let line = root.line();
            if line.has_ended() {
                return Err(root::Error::Ended);
            }
            Ok((line, root.a_use()))
        })
    }

    /// Starts the thread of the file with the buffer that `make` returns. That is called when nobody
    /// else reads or writes the file, and once its changes are watched.
    fn start(
        &self,
        id: FileId,
        make: impl FnOnce(BufferId, PathBuf) -> Result<Buffer, Error>,
    ) -> Result<(OpenCopy, Buffer), Error> {
        let not_read = |error| {
            Error::of_answer(format!("The file {} cannot be read", id.path), error)
        };
        let path = id.cwd.join(&id.path);
        let (line, in_use) = self.servers_of(&id.cwd).map_err(not_read)?;
        let (queue, jobs) = Queue::new();
        let opening = BufferId::next();
        let place = self.openings.enter(opening, &path, queue.clone());
        let place = place.map_err(|error| Error::Failed {
            what: format!("The file {} cannot be read", id.path),
            source: Arc::new(error),
        })?;
        let watch = self.openings.watch(&id.cwd, &path);
        let buffer = {
            let _turn = place.turn();
            make(opening, path.clone())?
        };

        let shown = self.open_files.open(&path, buffer.rope.clone());
        let shown = Arc::new(shown);
        let text = Text::new(buffer.rope.clone(), buffer.rev);
        let text = Arc::new(Mutex::new(text));
        let file = File {
            id: id.clone(),
            buffer: buffer.clone(),
            watch,
            servers: Told {
                line: line.clone(),
                _use: in_use,
                id: opening.0,
                path: path.clone(),
            },
            news: self.news.clone(),
            _text: shown.clone(),
            place,
        };
        file.start(jobs)
            .map_err(|error| Error::of_disk(&id.path, error))?;

        {
            let mut texts = self.texts.lock();
            texts.retain(|_, text| text.strong_count() > 0);
            texts.insert(id.clone(), Arc::downgrade(&text));
        }
        let asking = queue.clone();
        let in_order = move |ask| {
            if asking.send(Job::Do(ask)).is_err() {
                tracing::debug!("a question to the servers came after the end");
            }
        };
        let servers = LocalQuestions::new(
            line.clone(),
            id.cwd.clone(),
            path.clone(),
            in_order,
        );
        let copy = OpenCopy {
            line,
            queue,
            text,
            shown,
            servers,
            news: self.news.clone(),
            repositories: self.repositories.clone(),
            id,
            path,
        };
        Ok((copy, buffer))
    }
}

fn file_id(cwd: &Path, path: &str) -> FileId {
    FileId {
        cwd: cwd.to_path_buf(),
        path: path.to_string(),
    }
}

impl Copies for LocalCopies {
    fn news(&self) -> UnboundedReceiver<News> {
        self.news.subscribe()
    }

    fn open(&self, cwd: &Path, path: &str) -> Result<OpenedDocument, Error> {
        let file = cwd.join(path);
        let metadata =
            fs::metadata(&file).map_err(|error| Error::of_disk(path, error))?;
        // A device or a pipe has no end.
        if !metadata.is_file() {
            return Err(Error::NotFile(path.to_string()));
        }
        if let Some(why) = too_big(metadata.len()) {
            let path = path.to_string();
            return Err(Error::TooBig { path, why });
        }
        let read = |id, file| {
            Buffer::open(id, file).map_err(|error| match error {
                CannotOpen::NotText(_) => Error::NotText(path.to_string()),
                CannotOpen::Unreadable(error) => Error::of_disk(path, error),
            })
        };
        let (copy, buffer) = self.start(file_id(cwd, path), read)?;
        Ok(OpenedDocument {
            text: buffer.rope.to_string(),
            revision: buffer.rev,
            origin: origin_of(&buffer.text_from),
            is_read_only: is_read_only(&file),
            copy: Box::new(copy),
        })
    }

    fn reopen(
        &self,
        cwd: &Path,
        path: &str,
        text: DocumentText,
        origin: &DocumentOrigin,
    ) -> Result<Box<dyn DocumentCopy>, Error> {
        let from = stamp_of(origin).unwrap_or(DiskStamp::NoFile);
        let DocumentText { text, revision } = text;
        let (copy, _) = self.start(file_id(cwd, path), |id, file| {
            Ok(Buffer::reopened(id, file, &text, revision, from))
        })?;
        Ok(Box::new(copy))
    }

    fn text(&self, cwd: &Path, path: &str) -> Result<DocumentText, Error> {
        let text = self.texts.lock().get(&file_id(cwd, path)).cloned();
        let text = text.and_then(|it| it.upgrade());
        let text = text.ok_or_else(|| Error::NotOpen(path.to_string()))?;
        let text = text.lock();
        Ok(DocumentText {
            text: text.rope().to_string(),
            revision: text.rev(),
        })
    }

    fn grammars(&self, language: &'static Language) -> Result<Vec<Grammar>, Error> {
        let Some(grammars) = &self.grammars else {
            return Ok(Vec::new());
        };
        match grammars.load(language) {
            Ok(loaded) => Ok(loaded),
            Err(NoGrammar::Unknown) => Ok(Vec::new()),
            Err(NoGrammar::NotDownloaded { reason, is_new }) if !is_new => {
                tracing::debug!(
                    language = language.name,
                    reason,
                    "no colours for now"
                );
                Ok(Vec::new())
            }
            // The language is not in it: the same download is for all of them.
            Err(NoGrammar::NotDownloaded { reason, .. }) => {
                Err(Error::NoColours(format!(
                    "The colours of some languages have to be downloaded, and it has failed. \
                     The next file tries it again in a few minutes. {reason}"
                )))
            }
            Err(NoGrammar::Broken { reason }) => Err(Error::NoColours(format!(
                "{} has no colours. {reason}",
                language.name
            ))),
        }
    }
}

/// A larger file is not opened: the text is in the memory more than once, and a search in it would hold
/// the window up. Those for colours and for edits are in `limits`.
const LARGEST_FILE: u64 = 100 * 1024 * 1024;

/// Why a file of this length is not opened.
fn too_big(length: u64) -> Option<String> {
    const MB: u64 = 1024 * 1024;
    (length > LARGEST_FILE).then(|| {
        let (has, limit) = (length.div_ceil(MB), LARGEST_FILE / MB);
        format!("it has {has} MB and the limit is {limit} MB")
    })
}

/// The way to the thread of an open file. The text is here too, so that who reads files sees each edit
/// at once, however long a save takes.
struct OpenCopy {
    line: Line,
    queue: Queue,
    text: Arc<Mutex<Text>>,
    shown: Arc<buffer::OpenFile>,
    servers: LocalQuestions,
    news: Sender<News>,
    repositories: Option<Arc<LocalRepositories>>,
    id: FileId,
    path: PathBuf,
}

impl OpenCopy {
    /// The copy ends with the proxy of its folder, though it needs it for nothing but the language
    /// servers: the document opens it again then, which gives the new ones the whole text. It goes away
    /// once the servers run without the proxy.
    fn check(&self) -> Result<(), CopyEnded> {
        if self.line.has_ended() {
            Err(CopyEnded)
        } else {
            Ok(())
        }
    }

    fn send(&self, job: Job) -> Result<(), CopyEnded> {
        self.check()?;
        self.queue.send(job)
    }

    fn tell(&self, deltas: Vec<RopeDelta>, text: &Text) -> Result<(), CopyEnded> {
        self.shown.set(text.rope().clone());
        self.queue.send(Job::Changed {
            deltas,
            text: text.rope().clone(),
            rev: text.rev(),
        })
    }

    fn name(&self) -> String {
        let name = self.path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }
}

impl DocumentCopy for OpenCopy {
    fn change(
        &self,
        edits: Vec<DocumentEdit>,
        revision: u64,
    ) -> Result<(), CopyEnded> {
        self.check()?;
        let deltas = edits.into_iter().map(|edit| {
            RopeDelta::simple_edit(
                edit.range,
                Rope::from(edit.text),
                edit.length_before,
            )
        });
        let deltas: Vec<_> = deltas.collect();
        let mut text = self.text.lock();
        if text.update(&deltas, revision).is_ok() {
            return self.tell(deltas, &text);
        }
        // What does not follow the text here must not reach the servers either.
        if text.falls_out_of_step() {
            tracing::warn!(
                "change {revision} of {:?} does not follow change {}, the whole text is asked for",
                self.path,
                text.rev()
            );
            self.news.send(&News::OutOfStep(self.id.clone()));
        }
        Ok(())
    }

    fn replace(&self, text: String, revision: u64) -> Result<(), CopyEnded> {
        self.check()?;
        let mut own = self.text.lock();
        let whole = own.replace(&text, revision);
        self.tell(vec![whole], &own)
    }

    fn comes_from(&self, origin: &DocumentOrigin) -> Result<(), CopyEnded> {
        match stamp_of(origin) {
            Some(on_disk) => self.send(Job::ComesFrom(on_disk)),
            None => self.check(),
        }
    }

    fn took_disk_text(&self) -> Result<(), CopyEnded> {
        self.send(Job::TookDiskText)
    }

    fn save(&self, revision: u64) -> Result<Answer<Saved>, CopyEnded> {
        self.check()?;
        let asked = self.queue.ask(|end| Job::Save { rev: revision, end })?;
        let name = self.name();
        Ok(Box::new(move || {
            let end = asked.wait().map_err(|error| late(&name, "saved", error))?;
            let (saved, on_disk) = end.map_err(|error| {
                if error.is::<OutOfStep>() {
                    return CopyError::OutOfStep;
                }
                failed(&name, "saved", Arc::from(error.into_boxed_dyn_error()))
            })?;
            Ok(match saved {
                buffer::Saved::Written => Saved::Written(origin_of(&on_disk)),
                buffer::Saved::Refused(_) => Saved::Refused,
                buffer::Saved::Broken(message) => Saved::Broken {
                    message,
                    left: origin_of(&on_disk),
                },
            })
        }))
    }

    fn read_disk(&self) -> Result<Answer<OnDisk>, CopyEnded> {
        self.check()?;
        let asked = self.queue.ask(Job::Read)?;
        let (path, name) = (self.path.clone(), self.name());
        Ok(Box::new(move || {
            let read = asked.wait().map_err(|error| late(&name, "read", error))?;
            let read =
                read.map_err(|error| failed(&name, "read", Arc::new(error)))?;
            let Some(read) = read else {
                return Ok(OnDisk::NoFile);
            };
            let origin = origin_of(&read.stamp);
            let unreadable = |reason| OnDisk::Unreadable {
                reason,
                origin: origin.clone(),
            };
            let Ok(text) = String::from_utf8(read.bytes) else {
                return Ok(unreadable("it is not a text file".to_string()));
            };
            Ok(match too_big(text.len() as u64) {
                Some(reason) => unreadable(reason),
                None => OnDisk::Text {
                    text,
                    origin,
                    is_read_only: is_read_only(&path),
                },
            })
        }))
    }

    fn changes(&self) -> Result<Answer<Option<Vec<LineChange>>>, CopyEnded> {
        self.check()?;
        let Some(repositories) = self.repositories.clone() else {
            return Ok(Box::new(|| Ok(None)));
        };
        let (cwd, path) = (self.id.cwd.clone(), self.path.clone());
        Ok(Box::new(move || {
            let changes = repositories.line_changes(&cwd, &path);
            changes.map_err(|error| CopyError::Failed(Error::Git(error)))
        }))
    }

    fn servers(&self) -> &dyn LanguageServers {
        &self.servers
    }
}

type Cause = Arc<dyn std::error::Error + Send + Sync>;

fn failed(name: &str, what: &str, source: Cause) -> CopyError {
    let what = format!("{name} cannot be {what}: {source}");
    CopyError::Failed(Error::Failed { what, source })
}

fn late(name: &str, what: &str, error: NoAnswer) -> CopyError {
    match error {
        NoAnswer::Ended => CopyError::Ended,
        NoAnswer::Late => failed(name, what, Arc::new(error)),
    }
}

/// Whether the file is there and cannot be written. Asked by opening it, as only that knows of the
/// rights, the owner, a lock and a disk that is for reading only. Nothing is written.
fn is_read_only(path: &Path) -> bool {
    match OpenOptions::new().write(true).open(path) {
        Ok(_) => false,
        Err(error) => error.kind() != ErrorKind::NotFound,
    }
}

impl Drop for OpenCopy {
    fn drop(&mut self) {
        // Also after the end of the proxy: the thread of the file goes on without it.
        if self.queue.send(Job::Close).is_err() {
            tracing::debug!("a document was closed after its thread had ended");
        }
    }
}

fn origin_of(on_disk: &DiskStamp) -> DocumentOrigin {
    DocumentOrigin::new(serde_json::json!(on_disk).to_string())
}

/// Only `origin_of` makes them, so one that cannot be read is a fault of ours. Without it a save is
/// refused when there is a file.
fn stamp_of(origin: &DocumentOrigin) -> Option<DiskStamp> {
    let stamp = serde_json::from_str(origin.as_str());
    stamp
        .inspect_err(|error| {
            tracing::error!(%error, "the origin of a document is not known");
        })
        .ok()
}
