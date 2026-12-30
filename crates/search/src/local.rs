//! Search by the proxy of each folder.

use std::path::Path;

use events::Sender;
use futures::channel::mpsc::UnboundedReceiver;
use loadable::Listing;
use root::{Listener, Roots};
use rpc::core::CoreNotification;
use rpc::proxy::{
    FoundFile, FoundLine, ProxyNotification, ProxyRequest, ProxyResponse, SearchEnd,
};

use crate::{End, Error, FileMatches, Found, Id, LineMatch, Query, Searcher};

/// The files on the disk, an open one with its text of now.
pub struct LocalSearcher {
    roots: Roots,
    found: Sender<Found>,
}

impl LocalSearcher {
    /// Hears what the searches of each proxy find.
    #[must_use]
    pub fn new(roots: Roots) -> Self {
        let found = Sender::default();
        let telling = found.clone();
        roots.listen(move |cwd, _| Hears {
            cwd: cwd.to_path_buf(),
            found: telling.clone(),
        });
        Self { roots, found }
    }
}

struct Hears {
    cwd: std::path::PathBuf,
    found: Sender<Found>,
}

impl Listener for Hears {
    fn hear(&mut self, message: &CoreNotification) {
        if let CoreNotification::TextFound { search, files, end } = message {
            self.found
                .send(&found(&self.cwd, *search, files, end.as_ref()));
        }
    }
}

/// What the proxy has found, as the window takes it.
fn found(
    cwd: &Path,
    search: u64,
    files: &[FoundFile],
    end: Option<&SearchEnd>,
) -> Found {
    let line = |it: &FoundLine| LineMatch {
        line: it.line,
        cut: it.column,
        text: it.text.clone(),
        ranges: it.ranges.clone(),
    };
    let file = |it: &FoundFile| {
        let path = it.path.strip_prefix(cwd).unwrap_or(&it.path);
        FileMatches {
            path: path.to_string_lossy().into_owned(),
            lines: it.lines.iter().map(line).collect(),
        }
    };
    Found {
        search: Id::from(search),
        files: files.iter().map(file).collect(),
        end: end.map(|end| match end {
            SearchEnd::All => End::All,
            SearchEnd::Limit => End::Limit,
            SearchEnd::BadPattern(reason) => End::BadPattern(reason.clone()),
        }),
    }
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
        let request = ProxyRequest::GetFiles {
            left_out: left_out.to_vec(),
        };
        let answer = self.roots.ask(cwd, |root| match root.request(request)? {
            ProxyResponse::GetFilesResponse { items } => Ok(items),
            _ => Err(root::Error::Unexpected),
        });
        let items = answer.map_err(|error| Error::of_answer(cwd, error))?;
        let mut listing = Listing {
            items: Vec::with_capacity(items.len()),
            problems: Vec::new(),
        };
        for path in items {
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
        let request = ProxyRequest::GlobalSearch {
            search: search.number(),
            pattern: query.text.clone(),
            case_sensitive: query.is_case_sensitive,
            whole_word: query.is_whole_word,
            is_regex: query.is_regex,
            left_out: left_out.to_vec(),
        };
        let started = self.roots.ask(cwd, |root| root.request(request));
        started
            .map(drop)
            .map_err(|error| Error::of_answer(cwd, error))
    }

    fn stop(&self, cwd: &Path, search: Id) {
        if let Some(root) = self.roots.running(cwd) {
            let search = search.number();
            root.line().tell(ProxyNotification::StopSearch { search });
        }
    }
}
