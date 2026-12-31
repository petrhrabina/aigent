//! The open files, over the texts in `Documents`.

use std::path::Path;

use document::{
    Copies, DocumentCopy, DocumentOrigin, DocumentText, Error, News, OpenedDocument,
};
use futures::channel::mpsc::UnboundedReceiver;
use language::{Grammar, Language};

use crate::{FakeWorld, code, documents};

impl Copies for FakeWorld {
    fn news(&self) -> UnboundedReceiver<News> {
        self.copies_say.subscribe()
    }

    fn open(&self, cwd: &Path, path: &str) -> Result<OpenedDocument, Error> {
        let data = self.answer();
        // A file that a test has written need not be one that the world knows.
        let text = match self.documents.on_disk(cwd, path) {
            Some(text) => text,
            None => data.text(cwd, path)?,
        };
        // The server starts with the first file and looks at the whole project. It says it all again
        // with each next one.
        if let Some((_, all)) = code::main_folder(&data.diagnostics, cwd)
            && documents::serves(path)
        {
            for told in code::of_files(cwd, all) {
                self.send_servers(&lsp::News::Diagnostics(told));
            }
        }
        let say = self.copies_say.clone();
        self.documents.open(cwd, path, text, say)
    }

    fn reopen(
        &self,
        cwd: &Path,
        path: &str,
        text: DocumentText,
        origin: &DocumentOrigin,
    ) -> Result<Box<dyn DocumentCopy>, Error> {
        let say = self.copies_say.clone();
        Ok(self.documents.reopen(cwd, path, text, origin, say))
    }

    fn text(&self, cwd: &Path, path: &str) -> Result<DocumentText, Error> {
        let text = self.documents.text(cwd, path);
        text.ok_or_else(|| Error::NotOpen(path.to_string()))
    }

    /// The languages that are compiled in the kit have their colours without it.
    fn grammars(&self, _: &'static Language) -> Result<Vec<Grammar>, Error> {
        Ok(Vec::new())
    }
}
