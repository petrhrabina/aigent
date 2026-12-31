//! The thread of one open file. It alone reads and saves the file, and tells the language servers what
//! becomes of the document, all in the order it was asked for.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use buffer::disk::{self, OnDisk, Overwrite};
use buffer::{Buffer, OpenFile, Saved};
use crossbeam_channel::Receiver;
use events::Sender;
use floem_rope::{Rope, RopeDelta};
use root::{Line, Use};
use rpc::proxy::ProxyNotification;

use crate::openings::{Place, Watch};
use crate::queue::{Job, SaveEnd};
use crate::{FileId, News};

/// What the thread of an open file has.
pub(crate) struct File {
    pub id: FileId,
    pub buffer: Buffer,
    pub watch: Watch,
    pub servers: Told,
    pub news: Sender<News>,
    /// Who reads files sees the text until the last save has ended.
    pub _text: Arc<OpenFile>,
    pub place: Place,
}

impl File {
    /// Starts the thread, which ends with [`Job::Close`] after all that was asked for before it.
    pub(crate) fn start(self, jobs: Receiver<Job>) -> io::Result<()> {
        let name = self.buffer.path.file_name().unwrap_or_default();
        thread::Builder::new()
            .name(format!("file {}", name.display()))
            .spawn(move || self.run(jobs))
            .map(drop)
    }

    fn run(mut self, jobs: Receiver<Job>) {
        self.servers
            .opened(self.buffer.rope.clone(), self.buffer.rev);
        for job in &jobs {
            if matches!(job, Job::Close) {
                break;
            }
            self.act(job);
        }
        self.servers.closed();
        // Who waits for the end of this one learns it now.
        drop(jobs);
    }

    fn act(&mut self, job: Job) {
        let is_heard = match job {
            Job::Changed { deltas, text, rev } => {
                self.buffer.rope.clone_from(&text);
                self.buffer.rev = rev;
                self.servers.changed(deltas, text, rev);
                true
            }
            Job::ComesFrom(on_disk) => {
                self.buffer.text_from = on_disk;
                true
            }
            Job::TookDiskText => {
                self.servers.saved();
                true
            }
            Job::Save { rev, end } => end.send(self.save(rev)).is_ok(),
            Job::Read(answer) => {
                let read = {
                    let _turn = self.place.turn();
                    read_if_there(&self.buffer.path)
                };
                answer.send(read).is_ok()
            }
            Job::Do(act) => {
                act();
                true
            }
            Job::Look => {
                self.look();
                true
            }
            Job::Close => true,
        };
        if !is_heard {
            tracing::debug!("nobody waits for the answer of a file");
        }
    }

    fn save(&mut self, rev: u64) -> SaveEnd {
        let is_new;
        let saved = {
            let _turn = self.place.turn();
            is_new = !self.buffer.path.exists();
            // A folder that is gone is made again, the user wants the file to be there. What it may
            // write over is only what the text comes from.
            self.buffer.save(rev, true, &Overwrite::Nothing)?
        };
        if saved == Saved::Written {
            self.servers.saved();
            if is_new {
                self.watch.renew();
            }
        }
        Ok((saved, self.buffer.text_from.clone()))
    }

    /// Tells what another program has made of the file, if it has.
    fn look(&mut self) {
        let buffer = &mut self.buffer;
        if buffer.deleted || !buffer.path.is_file() {
            self.watch.renew();
        }
        let _turn = self.place.turn();
        let is_news = if buffer.path.is_file() {
            let written = buffer::get_mod_time(&buffer.path);
            let is_other = buffer.deleted || written != buffer.mod_time;
            buffer.mod_time = written;
            buffer.deleted = false;
            is_other
        } else {
            let has_gone = buffer.mod_time.is_some() && !buffer.deleted;
            buffer.deleted |= has_gone;
            has_gone
        };
        if is_news {
            self.news.send(&News::FileChanged(self.id.clone()));
        }
    }
}

/// Reads the file at `path`. `None` when there is none, also when it goes just before the read.
fn read_if_there(path: &Path) -> io::Result<Option<OnDisk>> {
    match disk::read(path) {
        Ok(read) => Ok(Some(read)),
        Err(_) if !path.is_file() => Ok(None),
        Err(error) => Err(error),
    }
}

/// Tells the language servers of one document, by the proxy of its folder. It goes away once the servers
/// run without the proxy.
pub(crate) struct Told {
    pub line: Line,
    /// The proxy must not end as an idle one.
    pub _use: Use,
    pub id: u64,
    pub path: PathBuf,
}

impl Told {
    fn opened(&self, text: Rope, rev: u64) {
        self.line.tell(ProxyNotification::DocumentOpened {
            id: self.id,
            path: self.path.clone(),
            text,
            rev,
        });
    }

    fn changed(&self, deltas: Vec<RopeDelta>, text: Rope, rev: u64) {
        self.line.tell(ProxyNotification::DocumentChanged {
            id: self.id,
            path: self.path.clone(),
            deltas,
            text,
            rev,
        });
    }

    fn saved(&self) {
        let (id, path) = (self.id, self.path.clone());
        self.line
            .tell(ProxyNotification::DocumentSaved { id, path });
    }

    fn closed(&self) {
        let (id, path) = (self.id, self.path.clone());
        self.line
            .tell(ProxyNotification::DocumentClosed { id, path });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A report of a change can come from a file that is deleted before it is read.
    #[test]
    fn a_file_that_goes_before_it_is_read_is_no_failure() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.txt");
        fs::write(&file, "alpha").unwrap();
        assert_eq!(read_if_there(&file).unwrap().unwrap().bytes, b"alpha");
        fs::remove_file(&file).unwrap();
        assert!(read_if_there(&file).unwrap().is_none(), "gone");
        fs::create_dir(&file).unwrap();
        assert!(read_if_there(&file).unwrap().is_none(), "a folder now");
    }
}
