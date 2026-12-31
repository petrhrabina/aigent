//! What the servers and the plugins of a folder say by themselves.

use crossbeam_channel::{Receiver, Sender};
use lsp_types::{
    LogMessageParams, MessageType, ProgressParams, PublishDiagnosticsParams,
    ShowMessageParams, WorkspaceEdit,
};

use crate::ids::PluginId;

/// What has happened, or what a server wants.
#[derive(Debug, Clone)]
pub enum Said {
    /// All that a server knows about a file, in place of what it has said before. What the others have
    /// said stays: each speaks of the text at the version it names.
    DiagnosticsPublished {
        /// Which one.
        server: PluginId,
        /// Of the file.
        diagnostics: PublishDiagnosticsParams,
    },
    /// A plugin or a language server has started or ended, so what is asked of them has other
    /// answers now.
    ServersChanged,
    /// A server knows more than when it was asked for the hints and the colours of its files, as after
    /// it has read the whole project.
    ServersKnowMore,
    /// A server wants files to be edited, as a part of a command that it carries out.
    EditAsked {
        /// It waits for [`Host::answer_edit`](crate::Host::answer_edit) with this number.
        id: u64,
        /// What it wants.
        edit: WorkspaceEdit,
    },
    /// How far a server is with a longer work.
    WorkProgressed {
        /// Which one. The tokens of two servers can be the same.
        server: PluginId,
        /// Of the work.
        progress: ProgressParams,
    },
    /// A language server has ended by itself or could not start. It does not start again until
    /// [`Host::restart`](crate::Host::restart).
    ServerFailed {
        /// Of its plugin.
        name: String,
        /// In a sentence without its full stop.
        why: String,
    },
    /// A message for the user.
    MessageSent {
        /// Who it is from.
        title: String,
        /// Its text and how bad it is.
        message: ShowMessageParams,
    },
    /// A server has written into its log.
    MessageLogged {
        /// Its text and how bad it is.
        message: LogMessageParams,
        /// Who it is from.
        target: String,
    },
    /// A line for our own log.
    Logged {
        /// How bad it is.
        level: LogLevel,
        /// Its text.
        message: String,
        /// What it is about.
        target: Option<String>,
    },
    /// The servers of the folder have ended, whatever the way. Nothing comes after it.
    Ended,
}

/// Takes it from any thread. A copy has the same listener.
#[derive(Clone)]
pub struct Sayer {
    tx: Sender<Said>,
    rx: Receiver<Said>,
}

impl Sayer {
    /// Nobody has said anything yet.
    #[must_use]
    pub fn new() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Self { tx, rx }
    }

    /// What was said and nobody has heard yet.
    #[must_use]
    pub fn rx(&self) -> &Receiver<Said> {
        &self.rx
    }

    pub(crate) fn say(&self, said: Said) {
        if let Err(err) = self.tx.send(said) {
            tracing::error!("{:?}", err);
        }
    }

    /// Has a line written into our log.
    pub fn log(&self, level: LogLevel, message: String, target: Option<String>) {
        self.say(Said::Logged {
            level,
            message,
            target,
        });
    }

    pub(crate) fn publish_diagnostics(
        &self,
        server: PluginId,
        diagnostics: PublishDiagnosticsParams,
    ) {
        self.say(Said::DiagnosticsPublished {
            server,
            diagnostics,
        });
    }

    /// A plugin or a server has started, ended or said what else it can do.
    pub fn servers_changed(&self) {
        self.say(Said::ServersChanged);
    }

    pub(crate) fn work_done_progress(
        &self,
        server: PluginId,
        progress: ProgressParams,
    ) {
        self.say(Said::WorkProgressed { server, progress });
    }

    pub(crate) fn server_failed(&self, name: String, why: String) {
        self.say(Said::ServerFailed { name, why });
    }

    pub(crate) fn show_message(&self, title: String, message: ShowMessageParams) {
        self.say(Said::MessageSent { title, message });
    }

    /// Tells the user that something is wrong. `title` says who it is from.
    pub fn show_error(&self, title: &str, message: String) {
        let typ = MessageType::ERROR;
        self.show_message(title.to_string(), ShowMessageParams { typ, message });
    }

    pub(crate) fn log_message(&self, message: LogMessageParams, target: String) {
        self.say(Said::MessageLogged { message, target });
    }

    pub(crate) fn ask_servers_again(&self) {
        self.say(Said::ServersKnowMore);
    }

    pub(crate) fn apply_edit(&self, id: u64, edit: WorkspaceEdit) {
        self.say(Said::EditAsked { id, edit });
    }
}

impl Default for Sayer {
    fn default() -> Self {
        Self::new()
    }
}

/// How bad a line of the log is.
#[derive(Debug, Clone, Copy)]
pub enum LogLevel {
    /// What is good to know.
    Info,
    /// What can be a mistake.
    Warn,
    /// What is wrong.
    Error,
    /// For who looks for a mistake.
    Debug,
    /// The same, and there is a lot of it.
    Trace,
}
