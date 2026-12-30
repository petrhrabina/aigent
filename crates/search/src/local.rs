//! Search in the files on the disk, each on a thread of its own.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use buffer::OpenFiles;
use events::Sender;
use futures::channel::mpsc::UnboundedReceiver;
use loadable::Listing;

use crate::{Error, Found, Id, Query, Searcher, text, walk};

/// The files on the disk, an open one with its text of now.
pub struct LocalSearcher {
    open: OpenFiles,
    found: Sender<Found>,
    searches: Mutex<HashMap<PathBuf, Searches>>,
}

impl LocalSearcher {
    /// Searches the files in `open` in their texts there.
    #[must_use]
    pub fn new(open: OpenFiles) -> Self {
        Self {
            open,
            found: Sender::default(),
            searches: Mutex::default(),
        }
    }

    fn searches_in(&self, cwd: &Path) -> Searches {
        let mut searches =
            self.searches.lock().unwrap_or_else(PoisonError::into_inner);
        searches.entry(cwd.to_path_buf()).or_default().clone()
    }
}

/// Nobody is there to hear them.
impl Drop for LocalSearcher {
    fn drop(&mut self) {
        let searches = self
            .searches
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        for searches in searches.values() {
            searches.stop_all();
        }
    }
}

/// Which searches of one folder still run: those whose number is not under this one. A new search has a
/// greater number than all before it, so it does not matter in which order the calls come.
#[derive(Clone, Default)]
struct Searches(Arc<AtomicU64>);

impl Searches {
    /// Ends the older ones. The result says whether the new one is over too.
    fn start(&self, search: Id) -> impl Fn() -> bool + Send + use<> {
        let search = search.number();
        self.0.fetch_max(search, Ordering::SeqCst);
        let oldest = self.0.clone();
        move || oldest.load(Ordering::Relaxed) > search
    }

    fn stop(&self, search: Id) {
        self.0
            .fetch_max(search.number().saturating_add(1), Ordering::SeqCst);
    }

    fn stop_all(&self) {
        self.0.store(u64::MAX, Ordering::SeqCst);
    }
}

/// The walk only leaves out what it cannot read, which would be the whole folder here.
fn is_readable(cwd: &Path) -> Result<(), Error> {
    fs::read_dir(cwd)
        .map(drop)
        .map_err(|error| match error.kind() {
            ErrorKind::NotFound => Error::NoFolder(cwd.to_path_buf()),
            _ => Error::Unreadable {
                cwd: cwd.to_path_buf(),
                source: Arc::new(error),
            },
        })
}

impl Searcher for LocalSearcher {
    fn found(&self) -> UnboundedReceiver<Found> {
        self.found.subscribe()
    }

    fn paths(
        &self,
        cwd: &Path,
        left_out: &[String],
    ) -> Result<Listing<String, Error>, Error> {
        is_readable(cwd)?;
        let mut listing = Listing::default();
        for path in walk::files(cwd, left_out) {
            match path.strip_prefix(cwd).unwrap_or(&path).to_str() {
                Some(path) => listing.items.push(path.to_string()),
                None => listing.problems.push(Error::NameNotText(path)),
            }
        }
        Ok(listing)
    }

    fn start(
        &self,
        cwd: &Path,
        query: &Query,
        left_out: &[String],
        search: Id,
    ) -> Result<(), Error> {
        is_readable(cwd)?;
        let is_over = self.searches_in(cwd).start(search);
        let (cwd, query) = (cwd.to_path_buf(), query.clone());
        let left_out = left_out.to_vec();
        let (open, found) = (self.open.clone(), self.found.clone());
        thread::spawn(move || {
            text::run(&query, &cwd, &left_out, &open, is_over, |files, end| {
                found.send(&Found { search, files, end });
            });
        });
        Ok(())
    }

    fn stop(&self, cwd: &Path, search: Id) {
        self.searches_in(cwd).stop(search);
    }
}
