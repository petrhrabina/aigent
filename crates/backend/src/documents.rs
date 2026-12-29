//! The open documents of one proxy: the way to the copy of each.

use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use domain::{
    Answer, BackendError, CopyEnded, CopyError, DocumentCopy, DocumentEdit,
    DocumentOrigin, DocumentText, LanguageServers, LineChange, OnDisk,
    OpenedDocument, Saved,
};
use floem_rope::{Rope, RopeDelta};
use rpc::{
    RpcError,
    buffer::BufferId,
    disk::{DiskStamp, Overwrite},
    proxy::{ProxyNotification, ProxyRequest, ProxyResponse},
    source_control as told,
};

use crate::handle::{Handle, Line, NoAnswer, Use};
use crate::language_server::number;

/// A larger file is not opened: the text is in the memory of the window and of the proxy, and a search
/// in it would hold the window up. The limits below, for colours and for edits, are in `document`.
const LARGEST_FILE: u64 = 100 * 1024 * 1024;

/// Why a file of this length is not opened.
pub(crate) fn too_big(length: u64) -> Option<String> {
    const MB: u64 = 1024 * 1024;
    (length > LARGEST_FILE).then(|| {
        let (has, limit) = (length.div_ceil(MB), LARGEST_FILE / MB);
        format!("it has {has} MB and the limit is {limit} MB")
    })
}

pub(crate) struct OpenCopy {
    _use: Use,
    pub(crate) line: Line,
    /// The folder of the proxy.
    pub(crate) cwd: PathBuf,
    /// Another opening of the same file has another one.
    id: BufferId,
    pub(crate) path: PathBuf,
}

impl OpenCopy {
    pub(crate) fn check(&self) -> Result<(), CopyEnded> {
        match self.line.has_ended() {
            true => Err(CopyEnded),
            false => Ok(()),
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
            Ok(_) => Err(failed(&name, "saved", NoAnswer::Unexpected)),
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
            Err(NoAnswer::Refused(error)) if error.code == RpcError::NO_FILE => {
                Ok(OnDisk::NoFile)
            }
            Ok(_) => Err(failed(&name, "read", NoAnswer::Unexpected)),
            Err(error) => Err(failed(&name, "read", error)),
        }))
    }

    fn changes(&self) -> Result<Answer<Option<Vec<LineChange>>>, CopyEnded> {
        self.check()?;
        let path = self.path.clone();
        let asked = self.line.ask(ProxyRequest::GitLineChanges { path });
        let name = self.name();
        Ok(Box::new(move || match asked.wait() {
            Ok(ProxyResponse::GitLineChangesResponse { changes }) => {
                Ok(changes.map(|all| all.into_iter().map(line_change).collect()))
            }
            Ok(_) => Err(failed(&name, "compared", NoAnswer::Unexpected)),
            Err(error) => Err(failed(&name, "compared", error)),
        }))
    }

    fn servers(&self) -> &dyn LanguageServers {
        self
    }
}

/// What it is of a text for the domain.
fn line_change(change: told::LineChange) -> LineChange {
    LineChange {
        start: change.start,
        count: change.count,
        removed: change.removed,
    }
}

fn failed(name: &str, what: &str, error: NoAnswer) -> CopyError {
    match error {
        NoAnswer::Ended => CopyError::Ended,
        NoAnswer::Refused(error) if error.code == RpcError::OUT_OF_STEP => {
            CopyError::OutOfStep
        }
        error => {
            let message = format!("{name} cannot be {what}: {error}");
            CopyError::Failed(BackendError::failed(message, error))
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

impl Handle {
    pub fn open_document(&self, path: PathBuf) -> Result<OpenedDocument, NoAnswer> {
        // Before the request: an opening whose answer nobody took is closed all the same.
        let copy = OpenCopy {
            _use: self.a_use(),
            line: self.line(),
            cwd: self.cwd().to_path_buf(),
            id: BufferId::next(),
            path: path.clone(),
        };
        let request = ProxyRequest::NewBuffer {
            buffer_id: copy.id,
            path,
        };
        match self.request(request)? {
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
            _ => Err(NoAnswer::Unexpected),
        }
    }

    pub fn reopen_document(
        &self,
        path: PathBuf,
        text: DocumentText,
        origin: &DocumentOrigin,
    ) -> Result<Box<dyn DocumentCopy>, NoAnswer> {
        let copy = OpenCopy {
            _use: self.a_use(),
            line: self.line(),
            cwd: self.cwd().to_path_buf(),
            id: BufferId::next(),
            path: path.clone(),
        };
        self.request(ProxyRequest::ReopenBuffer {
            buffer_id: copy.id,
            path,
            content: text.text,
            rev: text.revision,
            on_disk: stamp_of(origin).unwrap_or(DiskStamp::NoFile),
        })?;
        Ok(Box::new(copy))
    }

    /// `None` when the file is not open.
    pub fn document_text(
        &self,
        path: &Path,
    ) -> Result<Option<DocumentText>, NoAnswer> {
        let items = match self.request(ProxyRequest::GetOpenFilesContent {})? {
            ProxyResponse::GetOpenFilesContentResponse { items } => items,
            _ => return Err(NoAnswer::Unexpected),
        };
        let mut items = items.into_iter();
        let found =
            items.find(|item| item.uri.to_file_path().as_deref() == Ok(path));
        Ok(found.map(|item| DocumentText {
            text: item.text,
            revision: number(item.version),
        }))
    }
}
