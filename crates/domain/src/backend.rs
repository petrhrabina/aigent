//! The interface that all the data are behind. TS: `interface Backend`.

use serde_json::Value;
use std::path::{Path, PathBuf};

use futures::channel::mpsc::UnboundedReceiver;
use language::{Grammar, Language};

use crate::{
    BackendEvent, DocumentCopy, DocumentOrigin, DocumentText, OpenedDocument,
    Result, Workspace,
};

/// A part of what the window can do, by the calls it needs. A backend need not have all of them, see
/// [`Backend::offers`]; every one has the state of the window and events.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feature {
    /// The tree of files and the text of a file.
    Files,
    /// Language servers: what is wrong in the code, and what they know of it.
    LanguageServers,
}

/// The methods can take long, so they are called in the background.
pub trait Backend: Send + Sync {
    /// The name for the log.
    fn name(&self) -> &'static str;

    /// Whether the calls of `feature` work. The window hides what is not offered. A call that is
    /// made all the same ends with [`ErrorKind::NotOffered`].
    fn offers(&self, feature: Feature) -> bool;

    /// What the backend says by itself, from now on. It also tells so of a change that one of the
    /// calls below has made, if there is an event for it.
    fn events(&self) -> UnboundedReceiver<BackendEvent>;

    /// The workspace is no longer in the list, so what works over its folder ends. It can
    /// wait for it.
    fn forget_workspace(&self, workspace: &Workspace);

    /// What the window keeps under `key` between two runs, its shape is up to the window.
    ///
    /// # Errors
    ///
    /// Fails when it cannot be read. A key that was never written is `None`.
    fn ui_state(&self, key: &str) -> Result<Option<Value>>;
    /// Keeps `value` under `key`, in place of what was there.
    ///
    /// # Errors
    ///
    /// Fails when it cannot be written, what was there before stays.
    fn set_ui_state(&self, key: &str, value: &Value) -> Result<()>;

    /// Says over which folders the window works. The others need not be watched, and what serves them
    /// can end after a while. It does not wait.
    fn watch_folders(&self, folders: &[PathBuf]);

    /// Opens a file for the window and for the language servers. One that is no text or is too big
    /// is refused.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when there is no such file, [`ErrorKind::Refused`] when it is no
    /// text, no file or too big.
    fn open_document(&self, cwd: &Path, path: &str) -> Result<OpenedDocument>;
    /// Goes on with a document whose copy has ended, with its text of now. The file is not read and
    /// need not be there.
    ///
    /// # Errors
    ///
    /// Fails when what holds the copies does not start for the folder.
    fn reopen_document(
        &self,
        cwd: &Path,
        path: &str,
        text: DocumentText,
        origin: &DocumentOrigin,
    ) -> Result<Box<dyn DocumentCopy>>;
    /// What the backend has as the text of an open document, once it has taken all that came before
    /// this call.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotFound`] when the document is not open.
    fn document_text(&self, cwd: &Path, path: &str) -> Result<DocumentText>;
    /// The grammar for the colours of a language, after those that are used inside of its files. Can
    /// download it. None when there is none for now and it is no news, an error tells the user why.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Refused`] when the grammar cannot be downloaded or used, once for each try.
    fn grammars(&self, language: &'static Language) -> Result<Vec<Grammar>>;

    /// Ends the language servers of the folder and starts those that its open documents need, also
    /// one that has failed.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotOffered`] without language servers. A folder where none runs is no error.
    fn restart_servers(&self, cwd: &Path) -> Result<()>;

    /// The application ends. Ends the programs that would go on without it, and waits for them for a
    /// moment.
    fn end(&self) {}

    /// The end of the edit that [`BackendEvent::EditAsked`] has asked for, and why it was not done.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::NotOffered`] without language servers. A server that has ended meanwhile is no
    /// error.
    fn answer_edit(
        &self,
        cwd: &Path,
        id: u64,
        failure: Option<String>,
    ) -> Result<()>;
}
