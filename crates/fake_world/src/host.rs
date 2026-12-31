//! The language servers of all folders. What one says of a document is in `servers`.

use std::path::{Path, PathBuf};

use futures::channel::mpsc::UnboundedReceiver;

use crate::FakeWorld;

impl FakeWorld {
    /// The folders whose language servers the user has started again.
    pub fn restarts(&self) -> Vec<PathBuf> {
        self.data().restarts.clone()
    }

    /// Has a language server say something by itself.
    pub fn send_servers(&self, news: &lsp::News) {
        self.servers_say.send(news);
    }
}

impl lsp::Host for FakeWorld {
    fn news(&self) -> UnboundedReceiver<lsp::News> {
        self.servers_say.subscribe()
    }

    fn restart(&self, cwd: &Path) {
        self.data().restarts.push(cwd.to_path_buf());
    }

    /// It runs no commands, so it asks for no edits either.
    fn answer_edit(&self, _: &Path, _: u64, _: Option<String>) {}
}
