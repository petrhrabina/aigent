//! The interface that all the data are behind. TS: `interface Backend`.

use serde_json::Value;
use std::path::PathBuf;

use crate::{Result, Workspace};

/// The methods can take long, so they are called in the background.
pub trait Backend: Send + Sync {
    /// The name for the log.
    fn name(&self) -> &'static str;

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

    /// The application ends. Ends the programs that would go on without it, and waits for them for a
    /// moment.
    fn end(&self) {}
}
