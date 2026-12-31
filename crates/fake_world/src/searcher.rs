//! The search in the files of the world.

use std::path::Path;

use futures::channel::mpsc::UnboundedReceiver;
use search::{Error, Found, Id, Query, Searcher};

use crate::FakeWorld;

impl FakeWorld {
    /// Says that a search has found something.
    pub fn send_found(&self, found: &Found) {
        self.found.send(found);
    }
}

/// Each search is at its end once it was started.
impl Searcher for FakeWorld {
    fn found(&self) -> UnboundedReceiver<Found> {
        self.found.subscribe()
    }

    fn paths(
        &self,
        cwd: &Path,
        _: &[String],
    ) -> Result<loadable::Listing<String, Error>, Error> {
        let data = self.answer();
        let files = data.files_in(cwd);
        let files = files.map_err(|_| Error::NoFolder(cwd.to_path_buf()))?;
        let paths = files.paths().map(str::to_string);
        Ok(paths.collect::<Vec<_>>().into())
    }

    fn start(
        &self,
        cwd: &Path,
        query: &Query,
        _: &[String],
        search: Id,
    ) -> Result<(), Error> {
        let data = self.answer();
        let files = data.files_in(cwd);
        let files = files.map_err(|_| Error::NoFolder(cwd.to_path_buf()))?;
        let (files, end) = files.search_text(query);
        self.found.send(&Found {
            search,
            files,
            end: Some(end),
        });
        Ok(())
    }

    fn stop(&self, _: &Path, _: Id) {}
}
