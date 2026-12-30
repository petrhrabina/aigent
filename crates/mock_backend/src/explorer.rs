//! The files of the made-up folders, which nobody changes.

use std::path::{Path, PathBuf};

use explorer::{Entry, Error, Files};
use futures::channel::mpsc::UnboundedReceiver;
use loadable::Listing;

use crate::MockBackend;

impl Files for MockBackend {
    fn changed(&self) -> UnboundedReceiver<PathBuf> {
        self.files_changed.subscribe()
    }

    fn entries(
        &self,
        cwd: &Path,
        folder: &str,
        _: &[String],
    ) -> Result<Listing<Entry, Error>, Error> {
        let data = self.answer();
        let files = data.files_in(cwd);
        let files = files.map_err(|_| Error::NotFound(cwd.to_path_buf()))?;
        Ok(files.read_folder(folder).into())
    }

    fn lines(
        &self,
        cwd: &Path,
        path: &str,
        numbers: &[usize],
    ) -> Result<Vec<String>, Error> {
        let failed = |error| Error::unreadable(cwd.join(path), error);
        let data = self.answer();
        let text = match self.documents.on_disk(cwd, path) {
            Some(text) => text,
            None => data
                .files_in(cwd)
                .and_then(|files| files.text(path))
                .map_err(failed)?,
        };
        let line = |number: &usize| text.lines().nth(number.checked_sub(1)?);
        let lines = numbers.iter().map(|it| line(it).unwrap_or_default());
        Ok(lines.map(str::to_string).collect())
    }
}
