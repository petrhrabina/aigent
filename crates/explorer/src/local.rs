//! The files on the disk, read and watched by the proxy of each folder.

use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use events::Sender;
use fs::File;
use futures::channel::mpsc::UnboundedReceiver;
use loadable::Listing;
use proxy::search::LeftOut;
use root::{Listener, Roots};
use rpc::core::CoreNotification;
use rpc::proxy::{PathRequest, ProxyRequest, ProxyResponse};

use crate::{Entry, Error, Files};

/// Of a larger file no lines are read, as the search leaves it out too.
const LARGEST: u64 = 20 * 1024 * 1024;

/// The files on the disk.
pub struct LocalFiles {
    roots: Roots,
    changed: Sender<PathBuf>,
}

impl LocalFiles {
    /// Hears what changes in the folder of each proxy.
    #[must_use]
    pub fn new(roots: Roots) -> Self {
        let changed = Sender::default();
        let telling = changed.clone();
        roots.listen(move |cwd, _| Hears {
            cwd: cwd.to_path_buf(),
            changed: telling.clone(),
        });
        Self { roots, changed }
    }
}

struct Hears {
    cwd: PathBuf,
    changed: Sender<PathBuf>,
}

impl Listener for Hears {
    fn hear(&mut self, message: &CoreNotification) {
        if matches!(message, CoreNotification::WorkspaceFileChange) {
            self.changed.send(&self.cwd);
        }
    }
}

impl Files for LocalFiles {
    fn changed(&self) -> UnboundedReceiver<PathBuf> {
        self.changed.subscribe()
    }

    fn entries(
        &self,
        cwd: &Path,
        folder: &str,
        left_out: &[String],
    ) -> Result<Listing<Entry, Error>, Error> {
        // The root has an empty name, joining that would add a slash.
        let path = match folder {
            "" => cwd.to_path_buf(),
            folder => cwd.join(folder),
        };
        let request = ProxyRequest::ReadDir {
            path: PathRequest::Path(path.clone()),
        };
        let answer = self.roots.ask(cwd, |root| match root.request(request)? {
            ProxyResponse::ReadDirResponse { items, .. } => Ok(items),
            _ => Err(root::Error::Unexpected),
        });
        let items = match answer {
            Ok(items) => items,
            Err(_) if !path.exists() => return Err(Error::NotFound(path)),
            Err(error) => return Err(Error::unreadable(path, error)),
        };

        let mut listing = Listing::default();
        let rules = LeftOut::new(cwd, left_out);
        for item in items {
            if rules.has(&item.path, item.is_dir) {
                continue;
            }
            let name = item.path.file_name().and_then(|name| name.to_str());
            let Some(name) = name else {
                listing.problems.push(Error::NameNotText(item.path));
                continue;
            };
            listing.items.push(Entry {
                path: match folder {
                    "" => name.to_string(),
                    folder => format!("{folder}/{name}"),
                },
                name: name.to_string(),
                is_folder: item.is_dir,
            });
        }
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
