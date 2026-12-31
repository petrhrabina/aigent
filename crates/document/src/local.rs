//! The copies of the open documents that the proxy of each folder has, and the grammars.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use events::Sender;
use floem_rope::{Rope, RopeDelta};
use fs::OpenOptions;
use futures::channel::mpsc::UnboundedReceiver;
use git::{LineChange, LocalRepositories};
use grammars::{Grammars, NoGrammar};
use language::{Grammar, Language};
use lsp::{CopyEnded, LanguageServers, LocalQuestions};
use root::{Line, Listener, Root, Roots, Use};
use rpc::{
    RpcError,
    buffer::BufferId,
    core::CoreNotification,
    disk::{DiskStamp, Overwrite},
    proxy::{ProxyNotification, ProxyRequest, ProxyResponse},
};

use crate::{
    Answer, Copies, CopyError, DocumentCopy, DocumentEdit, DocumentOrigin,
    DocumentText, Error, FileId, News, OnDisk, OpenedDocument, Saved,
};

/// The copies in the proxy of each folder.
pub struct LocalCopies {
    roots: Roots,
    news: Sender<News>,
    /// `None` compares nothing with the last commit.
    repositories: Option<Arc<LocalRepositories>>,
    /// Without it only the languages that are compiled in the kit have colours.
    grammars: Option<Arc<Grammars>>,
}

impl LocalCopies {
    /// Hears what each proxy says of its open files. It has no repositories and no grammars.
    #[must_use]
    pub fn new(roots: Roots) -> Self {
        let news = Sender::default();
        let telling = news.clone();
        roots.listen(move |cwd, _| Hears {
            cwd: cwd.to_path_buf(),
            news: telling.clone(),
        });
        Self {
            roots,
            news,
            repositories: None,
            grammars: None,
        }
    }

    /// With the repositories that say which lines the last commit does not have. They have to see the
    /// texts of the same proxies.
    #[must_use]
    pub fn with_repositories(self, repositories: Arc<LocalRepositories>) -> Self {
        Self {
            repositories: Some(repositories),
            ..self
        }
    }

    fn copy(&self, root: &Root, path: PathBuf) -> OpenCopy {
        let cwd = root.cwd().to_path_buf();
        OpenCopy {
            _use: root.a_use(),
            line: root.line(),
            servers: LocalQuestions::new(root.line(), cwd.clone(), path.clone()),
            repositories: self.repositories.clone(),
            id: BufferId::next(),
            cwd,
            path,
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
}

struct Hears {
    cwd: PathBuf,
    news: Sender<News>,
}

impl Hears {
    fn file(&self, path: &Path) -> FileId {
        let inside = path.strip_prefix(&self.cwd).unwrap_or(path);
        FileId {
            cwd: self.cwd.clone(),
            path: inside.to_string_lossy().into_owned(),
        }
    }
}

impl Listener for Hears {
    fn hear(&mut self, message: &CoreNotification) {
        match message {
            CoreNotification::TextNeeded { path } => {
                self.news.send(&News::OutOfStep(self.file(path)));
            }
            CoreNotification::OpenFileChanged { path, .. } => {
                self.news.send(&News::FileChanged(self.file(path)));
            }
            _ => {}
        }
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
        // Before the request: an opening whose answer nobody took is closed all the same.
        let opened = self
            .roots
            .ask(cwd, |root| opened(root, self.copy(root, file)));
        opened.map_err(|error| match error {
            root::Error::Refused(error) if error.code == RpcError::NOT_TEXT => {
                Error::NotText(path.to_string())
            }
            error => not_read(path, error),
        })
    }

    fn reopen(
        &self,
        cwd: &Path,
        path: &str,
        text: DocumentText,
        origin: &DocumentOrigin,
    ) -> Result<Box<dyn DocumentCopy>, Error> {
        let file = cwd.join(path);
        let copy = self.roots.ask(cwd, |root| {
            opened_again(root, self.copy(root, file), text, origin)
        });
        copy.map_err(|error| not_read(path, error))
    }

    fn text(&self, cwd: &Path, path: &str) -> Result<DocumentText, Error> {
        let file = cwd.join(path);
        let text = self.roots.ask(cwd, |root| text_of(root, &file));
        text.map_err(|error| not_read(path, error))?
            .ok_or_else(|| Error::NotOpen(path.to_string()))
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

fn not_read(path: &str, error: root::Error) -> Error {
    Error::of_answer(format!("The file {path} cannot be read"), error)
}

/// A larger file is not opened: the text is in the memory of the window and of the proxy, and a search
/// in it would hold the window up. Those for colours and for edits are in `limits`.
const LARGEST_FILE: u64 = 100 * 1024 * 1024;

/// Why a file of this length is not opened.
fn too_big(length: u64) -> Option<String> {
    const MB: u64 = 1024 * 1024;
    (length > LARGEST_FILE).then(|| {
        let (has, limit) = (length.div_ceil(MB), LARGEST_FILE / MB);
        format!("it has {has} MB and the limit is {limit} MB")
    })
}

struct OpenCopy {
    _use: Use,
    line: Line,
    servers: LocalQuestions,
    repositories: Option<Arc<LocalRepositories>>,
    /// Another opening of the same file has another one.
    id: BufferId,
    cwd: PathBuf,
    path: PathBuf,
}

impl OpenCopy {
    fn check(&self) -> Result<(), CopyEnded> {
        if self.line.has_ended() {
            Err(CopyEnded)
        } else {
            Ok(())
        }
    }

    /// A message that was sent right before the proxy has ended is lost and nobody says so, the next
    /// one is an error.
    fn send(&self, message: ProxyNotification) -> Result<(), CopyEnded> {
        self.check()?;
        self.line.tell(message);
        Ok(())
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
        let deltas = edits.into_iter().map(|edit| {
            RopeDelta::simple_edit(
                edit.range,
                Rope::from(edit.text),
                edit.length_before,
            )
        });
        self.send(ProxyNotification::Update {
            buffer_id: self.id,
            path: self.path.clone(),
            deltas: deltas.collect(),
            rev: revision,
        })
    }

    fn replace(&self, text: String, revision: u64) -> Result<(), CopyEnded> {
        self.send(ProxyNotification::SetText {
            buffer_id: self.id,
            path: self.path.clone(),
            text,
            rev: revision,
        })
    }

    fn comes_from(&self, origin: &DocumentOrigin) -> Result<(), CopyEnded> {
        match stamp_of(origin) {
            Some(on_disk) => self.send(ProxyNotification::TextComesFrom {
                path: self.path.clone(),
                on_disk,
            }),
            None => self.check(),
        }
    }

    fn took_disk_text(&self) -> Result<(), CopyEnded> {
        let path = self.path.clone();
        self.send(ProxyNotification::TookDiskText { path })
    }

    fn save(&self, revision: u64) -> Result<Answer<Saved>, CopyEnded> {
        self.check()?;
        let asked = self.line.ask(ProxyRequest::Save {
            rev: revision,
            path: self.path.clone(),
            // A folder that is gone is made again, the user wants the file to be there.
            create_parents: true,
            autosave: false,
            // What it may write over says `comes_from`.
            over: Overwrite::Nothing,
        });
        let name = self.name();
        Ok(Box::new(move || match asked.wait() {
            Ok(ProxyResponse::SaveResponse { on_disk }) => {
                Ok(Saved::Written(origin_of(on_disk)))
            }
            Ok(ProxyResponse::SaveRefused { .. }) => Ok(Saved::Refused),
            Ok(ProxyResponse::SaveBroken { message, on_disk }) => {
                let left = origin_of(on_disk);
                Ok(Saved::Broken { message, left })
            }
            Ok(_) => Err(failed(&name, "saved", root::Error::Unexpected)),
            Err(error) => Err(failed(&name, "saved", error)),
        }))
    }

    fn read_disk(&self) -> Result<Answer<OnDisk>, CopyEnded> {
        self.check()?;
        let path = self.path.clone();
        let asked = self.line.ask(ProxyRequest::ReadDiskText { path });
        let (path, name) = (self.path.clone(), self.name());
        Ok(Box::new(move || match asked.wait() {
            Ok(ProxyResponse::DiskText { content, on_disk }) => {
                let origin = origin_of(Some(on_disk));
                Ok(match too_big(content.len() as u64) {
                    Some(reason) => OnDisk::Unreadable { reason, origin },
                    None => OnDisk::Text {
                        text: content,
                        origin,
                        is_read_only: is_read_only(&path),
                    },
                })
            }
            Ok(ProxyResponse::DiskNotText { on_disk }) => Ok(OnDisk::Unreadable {
                reason: "it is not a text file".to_string(),
                origin: origin_of(Some(on_disk)),
            }),
            Err(root::Error::Refused(error)) if error.code == RpcError::NO_FILE => {
                Ok(OnDisk::NoFile)
            }
            Ok(_) => Err(failed(&name, "read", root::Error::Unexpected)),
            Err(error) => Err(failed(&name, "read", error)),
        }))
    }

    fn changes(&self) -> Result<Answer<Option<Vec<LineChange>>>, CopyEnded> {
        self.check()?;
        let path = self.path.clone();
        let Some(repositories) = self.repositories.clone() else {
            return Ok(Box::new(|| Ok(None)));
        };
        // The repositories see the text of now only when the proxy has taken all that was written.
        let taken = self.line.ask(ProxyRequest::TakeChanges {});
        let (cwd, name) = (self.cwd.clone(), self.name());
        Ok(Box::new(move || {
            let taken = taken.wait();
            taken.map_err(|error| failed(&name, "compared", error))?;
            let changes = repositories.line_changes(&cwd, &path);
            changes.map_err(|error| CopyError::Failed(Error::Git(error)))
        }))
    }

    fn servers(&self) -> &dyn LanguageServers {
        &self.servers
    }
}

fn failed(name: &str, what: &str, error: root::Error) -> CopyError {
    match error {
        root::Error::Ended => CopyError::Ended,
        root::Error::Refused(error) if error.code == RpcError::OUT_OF_STEP => {
            CopyError::OutOfStep
        }
        error => {
            let what = format!("{name} cannot be {what}: {error}");
            CopyError::Failed(Error::Failed {
                what,
                source: error,
            })
        }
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
        let closed = self.send(ProxyNotification::CloseBuffer {
            buffer_id: self.id,
            path: self.path.clone(),
        });
        if closed.is_err() {
            tracing::debug!("a document was closed after its proxy had ended");
        }
    }
}

fn origin_of(on_disk: Option<DiskStamp>) -> DocumentOrigin {
    let on_disk = on_disk.unwrap_or(DiskStamp::NoFile);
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

fn opened(root: &Root, copy: OpenCopy) -> Result<OpenedDocument, root::Error> {
    let request = ProxyRequest::NewBuffer {
        buffer_id: copy.id,
        path: copy.path.clone(),
    };
    match root.request(request)? {
        ProxyResponse::NewBufferResponse {
            content,
            rev,
            text_from,
            ..
        } => Ok(OpenedDocument {
            text: content,
            revision: rev,
            origin: origin_of(text_from),
            is_read_only: is_read_only(&copy.path),
            copy: Box::new(copy),
        }),
        _ => Err(root::Error::Unexpected),
    }
}

fn opened_again(
    root: &Root,
    copy: OpenCopy,
    text: DocumentText,
    origin: &DocumentOrigin,
) -> Result<Box<dyn DocumentCopy>, root::Error> {
    root.request(ProxyRequest::ReopenBuffer {
        buffer_id: copy.id,
        path: copy.path.clone(),
        content: text.text,
        rev: text.revision,
        on_disk: stamp_of(origin).unwrap_or(DiskStamp::NoFile),
    })?;
    Ok(Box::new(copy))
}

/// `None` when the file is not open.
fn text_of(root: &Root, path: &Path) -> Result<Option<DocumentText>, root::Error> {
    let answer = root.request(ProxyRequest::GetOpenFilesContent {})?;
    let ProxyResponse::GetOpenFilesContentResponse { items } = answer else {
        return Err(root::Error::Unexpected);
    };
    let mut items = items.into_iter();
    let found = items.find(|item| item.uri.to_file_path().as_deref() == Ok(path));
    Ok(found.map(|item| DocumentText {
        text: item.text,
        // The versions of the protocol have a sign, ours begin at zero.
        revision: item.version.max(0).unsigned_abs().into(),
    }))
}
