//! The files on the disk.

use std::cmp::Ordering;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use events::Sender;
use fs::{File, LeftOut, Watches};
use futures::channel::mpsc::UnboundedReceiver;
use loadable::Listing;

use crate::watch::Watch;
use crate::{Entry, Error, Files};

/// Of a larger file no lines are read, as the search leaves it out too.
const LARGEST: u64 = 20 * 1024 * 1024;

/// The files on the disk.
pub struct LocalFiles {
    watch: Arc<Watch>,
    changed: Sender<PathBuf>,
}

impl LocalFiles {
    /// Hears of the changes by `watches`.
    #[must_use]
    pub fn new(watches: Watches) -> Self {
        let changed = Sender::default();
        Self {
            watch: Arc::new(Watch::new(watches, changed.clone())),
            changed,
        }
    }
}

/// Folders first, and numbers in the names by their value.
fn in_order(one: &Entry, other: &Entry) -> Ordering {
    let by_name = || {
        let [one, other] = [one, other].map(|it| it.name.to_lowercase());
        human_sort::compare(&one, &other)
    };
    other.is_folder.cmp(&one.is_folder).then_with(by_name)
}

impl Files for LocalFiles {
    fn changed(&self) -> UnboundedReceiver<PathBuf> {
        self.changed.subscribe()
    }

    fn watch(&self, cwd: Option<&Path>) {
        self.watch.want(cwd);
        let watch = self.watch.clone();
        thread::spawn(move || watch.settle());
    }

    fn entries(
        &self,
        cwd: &Path,
        folder: &str,
        left_out: &[String],
    ) -> Result<Listing<Entry, Error>, Error> {
        // One that was not there before is watched before it is read, so that no change is missed.
        self.watch.settle();
        // The root has an empty name, joining that would add a slash.
        let path = match folder {
            "" => cwd.to_path_buf(),
            folder => cwd.join(folder),
        };
        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Err(Error::NotFound(path));
            }
            Err(error) => return Err(Error::unreadable(path, error)),
        };

        let mut listing = Listing::default();
        let rules = LeftOut::new(cwd, left_out);
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry.path(),
                Err(error) => {
                    tracing::warn!(
                        "an entry of {path:?} could not be read and is left out: {error:#}"
                    );
                    continue;
                }
            };
            let is_folder = entry.is_dir();
            if rules.has(&entry, is_folder) {
                continue;
            }
            let name = entry.file_name().and_then(|name| name.to_str());
            let Some(name) = name else {
                listing.problems.push(Error::NameNotText(entry));
                continue;
            };
            listing.items.push(Entry {
                path: match folder {
                    "" => name.to_string(),
                    folder => format!("{folder}/{name}"),
                },
                name: name.to_string(),
                is_folder,
            });
        }
        listing.items.sort_by(in_order);
        Ok(listing)
    }

    fn lines(
        &self,
        cwd: &Path,
        path: &str,
        numbers: &[usize],
    ) -> Result<Vec<String>, Error> {
        let path = cwd.join(path);
        let mut bytes = Vec::new();
        let read = File::open(&path)
            .and_then(|file| file.take(LARGEST + 1).read_to_end(&mut bytes));
        match read {
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Err(Error::NotFound(path));
            }
            Err(error) => return Err(Error::unreadable(path, error)),
        }
        if bytes.len() as u64 > LARGEST {
            return Ok(vec![String::new(); numbers.len()]);
        }
        let text = String::from_utf8_lossy(&bytes);
        let all: Vec<_> = text.lines().collect();
        let line = |number: &usize| {
            let line = number.checked_sub(1).and_then(|ix| all.get(ix));
            line.map_or_default(ToString::to_string)
        };
        Ok(numbers.iter().map(line).collect())
    }
}
