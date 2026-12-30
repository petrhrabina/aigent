use std::path::PathBuf;
use std::sync::Arc;

use futures::channel::mpsc::UnboundedReceiver;
use serde_json::Value;

use crate::{Configuration, Error};

/// A file that the user can write by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum File {
    /// `settings.toml`
    Settings,
    /// `keymap.toml`
    Keys,
}

/// The files of the settings and of the keys. All but [`Self::now`] waits for the disk, so it belongs to a
/// background thread.
pub trait Files: Send + Sync {
    /// What the files said the last time they were read. It does not wait.
    fn now(&self) -> Arc<Configuration>;

    /// Tells from now on that [`Self::now`] has another answer.
    fn changed(&self) -> UnboundedReceiver<()>;

    /// Writes one setting to its file, `None` takes it out so that the default one holds. The rest of the
    /// file stays as the user has it. [`Self::now`] knows it then.
    ///
    /// # Errors
    ///
    /// [`Error::Broken`] when the file has a mistake or the value is not one of this setting. The others
    /// when the disk fails.
    fn set(&self, key: &str, value: Option<&Value>) -> Result<(), Error>;

    /// Where the file is. One that is not there is made, with an example in it.
    ///
    /// # Errors
    ///
    /// [`Error::Unwritable`] when it cannot be made.
    fn path(&self, file: File) -> Result<PathBuf, Error>;
}
