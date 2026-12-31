//! Git over the texts in `Documents`.

use std::path::Path;

use futures::channel::mpsc::UnboundedReceiver;
use git::{Changed, Error, Patch, Repositories, Status};

use crate::FakeWorld;

impl FakeWorld {
    /// Makes the next commit fail, as a hook of the repository can.
    pub fn refuse_next_commit(&self, refusal: &str) {
        self.data().next_commit = Some(Error::refused(refusal));
    }

    fn has_folder(&self, cwd: &Path) -> Result<(), Error> {
        let known = self.answer().check_folder(cwd);
        known.map_err(|_| Error::NoFolder(cwd.to_path_buf()))
    }

    /// Says that something is another in git.
    pub fn send_git(&self, changed: &Changed) {
        self.documents.changed.send(changed);
    }

    pub(crate) fn git_changed(&self, cwd: &Path) {
        let cwd = cwd.to_path_buf();
        self.send_git(&Changed::Status(cwd.clone()));
        self.send_git(&Changed::Patches(cwd));
    }
}

/// Over the texts in `Documents`, nothing is on the disk.
impl Repositories for FakeWorld {
    fn changed(&self) -> UnboundedReceiver<Changed> {
        self.documents.changed.subscribe()
    }

    fn status(&self, cwd: &Path) -> Result<Status, Error> {
        self.has_folder(cwd)?;
        Ok(Status {
            branch: Some(self.data().branch(cwd)),
            changes: self.documents.changes(cwd),
            ..Status::default()
        })
    }

    fn diff(&self, cwd: &Path, path: Option<&str>) -> Result<Patch, Error> {
        self.has_folder(cwd)?;
        Ok(self.documents.patch(cwd, path))
    }

    fn set_staged(
        &self,
        cwd: &Path,
        paths: &[String],
        is_staged: bool,
    ) -> Result<(), Error> {
        self.has_folder(cwd)?;
        self.documents.stage(cwd, paths, is_staged)?;
        self.git_changed(cwd);
        Ok(())
    }

    fn commit(&self, cwd: &Path, message: &str) -> Result<(), Error> {
        if message.trim().is_empty() {
            return Err(Error::refused("A commit needs a message"));
        }
        self.has_folder(cwd)?;
        if let Some(refusal) = self.data().next_commit.take() {
            return Err(refusal);
        }
        self.documents.commit(cwd)?;
        self.git_changed(cwd);
        Ok(())
    }

    fn throw_away(&self, cwd: &Path, paths: &[String]) -> Result<(), Error> {
        self.has_folder(cwd)?;
        self.documents.throw_away(cwd, paths)?;
        for path in paths {
            self.file_changed(cwd, path);
        }
        self.git_changed(cwd);
        Ok(())
    }
}
