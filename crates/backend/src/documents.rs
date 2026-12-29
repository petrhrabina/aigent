//! The open documents of one proxy: the way to the copy of each.

use std::path::{Path, PathBuf};

use domain::{
    CopyEnded, DocumentCopy, DocumentEdit, DocumentOrigin, DocumentText,
    OpenedDocument,
};
use floem_rope::{Rope, RopeDelta};
use rpc::{
    buffer::BufferId,
    disk::DiskStamp,
    proxy::{ProxyNotification, ProxyRequest, ProxyResponse, ProxyRpcHandler},
};

use crate::handle::{Ended, Handle, NoAnswer, is_closed};
use crate::language_server::number;

/// The queue of the proxy takes the messages in the order they come and has no limit, so a call does
/// not wait however far behind the proxy is.
struct OpenCopy {
    rpc: ProxyRpcHandler,
    ended: Ended,
    /// Another opening of the same file has another one.
    id: BufferId,
    path: PathBuf,
}

impl OpenCopy {
    /// A message that was sent right before the proxy has ended is lost and nobody says so, the next
    /// one is an error.
    fn send(&self, message: ProxyNotification) -> Result<(), CopyEnded> {
        if is_closed(&self.ended) {
            return Err(CopyEnded);
        }
        self.rpc.notification(message);
        Ok(())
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
        match serde_json::from_str::<DiskStamp>(origin.as_str()) {
            Ok(on_disk) => self.send(ProxyNotification::TextComesFrom {
                path: self.path.clone(),
                on_disk,
            }),
            // Only `origin_of` makes them.
            Err(error) => {
                tracing::error!(%error, "the origin of a document is not known");
                Ok(())
            }
        }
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

impl Handle {
    pub fn open_document(&self, path: PathBuf) -> Result<OpenedDocument, NoAnswer> {
        // Before the request: an opening whose answer nobody took is closed all the same.
        let copy = OpenCopy {
            rpc: self.rpc.clone(),
            ended: self.ended.clone(),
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
                copy: Box::new(copy),
            }),
            _ => Err(NoAnswer::Unexpected),
        }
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
