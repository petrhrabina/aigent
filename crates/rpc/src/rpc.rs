#![allow(clippy::manual_clamp)]

pub mod buffer;
pub mod core;
pub(crate) mod counter;
pub mod dap_types;
pub mod disk;
pub mod file;
pub mod file_line;
mod parse;
pub mod plugin;
pub mod proxy;
pub mod source_control;
pub mod stdio;
pub mod style;
pub mod terminal;

pub use parse::{Call, RequestId, RpcObject};
use serde::{Deserialize, Serialize};

#[derive(Debug)]
pub enum RpcMessage<Req, Notif, Resp> {
    Request(RequestId, Req),
    Response(RequestId, Resp),
    Notification(Notif),
    Error(RequestId, RpcError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    /// The code of an autosave that would write a file another program has deleted.
    pub const FILE_DELETED: i64 = 1;

    /// The code of a read of a file that is no UTF-8 text.
    pub const NOT_TEXT: i64 = 2;

    /// The code of a save of another text than the proxy has: the last changes were lost on the way.
    pub const OUT_OF_STEP: i64 = 3;

    /// The code of a read of a file that is not there.
    pub const NO_FILE: i64 = 4;

    /// git has run and refused it, `message` is what it has said.
    pub const REFUSED_BY_GIT: i64 = 5;

    /// The error of a request that nobody is there to answer any more.
    pub const HAS_STOPPED: &str = "the plugin or language server has stopped";

    /// The error of a request made while no plugin is installed.
    pub const NO_PLUGIN: &str = "no available plugin could make a callback, because the plugins list is empty";

    /// The error of a request to a server that has not said it answers that method, or not for
    /// that document.
    pub const NOT_CAPABLE: &str = "server not capable";

    /// The error of a request a server answered with `null`: it has nothing to say there.
    pub const NOTHING: &str = "the server has nothing to say";

    /// What the Language Server Protocol names RequestCancelled, ContentModified and
    /// ServerCancelled: the text or the server's state changed under the request.
    const OUTDATED: [i64; 3] = [Self::CANCELLED, -32801, -32802];

    /// The code of a request that was given up before its answer came.
    const CANCELLED: i64 = -32800;

    pub fn cancelled() -> Self {
        Self {
            code: Self::CANCELLED,
            message: "the request was given up".to_string(),
        }
    }

    /// Whether the answer would speak of a text or a state that is no more, so asking again can help.
    pub fn is_outdated(&self) -> bool {
        Self::OUTDATED.contains(&self.code)
    }

    /// Whether the request ended so in ordinary use, with nothing wrong: no server has the
    /// feature or something to say, or the request is outdated. Why a server stopped is logged
    /// where it stops.
    pub fn is_expected(&self) -> bool {
        self.is_outdated()
            || [
                Self::HAS_STOPPED,
                Self::NO_PLUGIN,
                Self::NOT_CAPABLE,
                Self::NOTHING,
            ]
            .contains(&self.message.as_str())
    }
}
