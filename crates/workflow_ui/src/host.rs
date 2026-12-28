//! What the panel needs of the app.

use bridge::RpcError;
use serde_json::Value;

/// Takes the answer to a request.
pub type Answer = Box<dyn FnOnce(Result<Value, RpcError>)>;

/// Takes the names of the services the bridge offers.
pub type Introduced = Box<dyn FnOnce(Result<Vec<String>, RpcError>)>;

/// The app around the panel.
pub trait Host {
    /// Whether the settings name a program for the bridge. Tracked.
    fn is_set_up(&self) -> bool;

    /// Asks the bridge what it offers, which starts it when it does not run.
    fn introduce(&self, done: Introduced);

    /// Sends a request to the bridge.
    fn request(&self, method: &'static str, params: Value, done: Answer);

    /// Opens the page with `route`. The error is for the user.
    fn open_page(&self, route: &str) -> Result<(), String>;
}
