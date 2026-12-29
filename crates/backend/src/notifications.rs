//! What a proxy says by itself, taken apart in one place.

use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crossbeam_channel::Sender;
use domain::{
    BackendEvent, EventSender, FileMatches, LineMatch, SearchEnd, SearchId,
};
use lsp_types::MessageType;
use parking_lot::Mutex;
use rpc::{
    RequestId,
    core::{CoreHandler, CoreNotification, CoreRequest, LogLevel},
    proxy::{self, FoundFile, FoundLine},
    source_control::DiffInfo,
};

use crate::language_server;

/// The state of git as the proxy told it last, `None` before the first time.
pub(crate) type KnownGit = Arc<Mutex<Option<DiffInfo>>>;

/// Runs on a thread of its own and turns the notifications of one proxy into events of the domain.
pub(crate) struct Reader {
    cwd: PathBuf,
    events: EventSender,
    git: KnownGit,
    /// Dropped once the state of git is known, which wakes who waits for it.
    telling: Option<Sender<Infallible>>,
}

impl Reader {
    pub fn new(
        cwd: PathBuf,
        events: EventSender,
        git: KnownGit,
        telling: Sender<Infallible>,
    ) -> Self {
        Self {
            cwd,
            events,
            git,
            telling: Some(telling),
        }
    }
}

impl CoreHandler for Reader {
    fn handle_notification(&mut self, notification: CoreNotification) {
        let cwd = || self.cwd.clone();
        match notification {
            CoreNotification::WorkspaceFileChange => {
                self.events.send(&BackendEvent::FilesChanged { cwd: cwd() });
            }
            CoreNotification::DiffInfo { diff } => {
                *self.git.lock() = Some(diff);
                self.telling = None;
                self.events.send(&BackendEvent::GitChanged { cwd: cwd() });
            }
            CoreNotification::PatchesChanged {} => {
                self.events
                    .send(&BackendEvent::PatchesChanged { cwd: cwd() });
            }
            CoreNotification::TextFound {
                search: number,
                files,
                end,
            } => {
                let found = found(&self.cwd, number, files, end);
                self.events.send(&found);
            }

            // What went wrong in the proxy and in the plugins belongs to the journal.
            CoreNotification::ShowMessage { title, message } => {
                log_message(message.typ, &format!("{title}: {}", message.message));
            }
            CoreNotification::LogMessage { message, target } => {
                log_message(message.typ, &format!("{target}: {}", message.message));
            }
            CoreNotification::Log {
                level,
                message,
                target,
            } => log(level, target.as_deref(), &message),

            CoreNotification::PublishDiagnostics {
                server,
                diagnostics,
            } => {
                let diagnostics =
                    language_server::diagnostics_of(&self.cwd, server, diagnostics);
                if let Some(diagnostics) = diagnostics {
                    self.events.send(&BackendEvent::Diagnostics(diagnostics));
                }
            }
            CoreNotification::TextNeeded { path } => {
                self.events.send(&BackendEvent::DocumentOutOfStep {
                    cwd: cwd(),
                    path: language_server::path_from(&self.cwd, &path),
                });
            }

            CoreNotification::OpenFileChanged { path, .. } => {
                self.events.send(&BackendEvent::DocumentFileChanged {
                    cwd: cwd(),
                    path: language_server::path_from(&self.cwd, &path),
                });
            }

            // Nothing in the window reads these yet, each comes with its phase of docs/plan.md.
            // They are named so that a new one has to be thought of.
            CoreNotification::CompletionResponse { .. }
            | CoreNotification::SignatureHelpResponse { .. }
            | CoreNotification::OpenPaths { .. }
            | CoreNotification::ServerStatus { .. }
            | CoreNotification::ServersChanged {}
            | CoreNotification::WorkDoneProgress { .. }
            | CoreNotification::LspCancel { .. }
            | CoreNotification::VoltInstalled { .. }
            | CoreNotification::VoltInstalling { .. }
            | CoreNotification::VoltRemoved { .. }
            | CoreNotification::UpdateTerminal { .. }
            | CoreNotification::TerminalLaunchFailed { .. }
            | CoreNotification::TerminalProcessId { .. }
            | CoreNotification::TerminalProcessStopped { .. }
            | CoreNotification::RunInTerminal { .. }
            | CoreNotification::DapStopped { .. }
            | CoreNotification::DapContinued { .. }
            | CoreNotification::DapBreakpointsResp { .. } => {
                tracing::trace!("a notification of the proxy has no reader yet");
            }
        }
    }

    fn handle_request(&mut self, _: RequestId, request: CoreRequest) {
        match request {}
    }
}

/// What the proxy has found, as the window takes it.
fn found(
    cwd: &Path,
    search: u64,
    files: Vec<FoundFile>,
    end: Option<proxy::SearchEnd>,
) -> BackendEvent {
    let line = |it: FoundLine| LineMatch {
        line: it.line,
        cut: it.column,
        text: it.text,
        ranges: it.ranges,
    };
    let file = |it: FoundFile| FileMatches {
        path: language_server::path_from(cwd, &it.path),
        lines: it.lines.into_iter().map(line).collect(),
    };
    BackendEvent::TextFound {
        search: SearchId::from(search),
        files: files.into_iter().map(file).collect(),
        end: end.map(|end| match end {
            proxy::SearchEnd::All => SearchEnd::All,
            proxy::SearchEnd::Limit => SearchEnd::Limit,
            proxy::SearchEnd::BadPattern(reason) => SearchEnd::BadPattern(reason),
        }),
    }
}

fn log_message(kind: MessageType, message: &str) {
    match kind {
        MessageType::ERROR => tracing::error!("{message}"),
        MessageType::WARNING => tracing::warn!("{message}"),
        _ => tracing::debug!("{message}"),
    }
}

fn log(level: LogLevel, of: Option<&str>, message: &str) {
    let of = of.unwrap_or("the proxy");
    match level {
        LogLevel::Error => tracing::error!("{of}: {message}"),
        LogLevel::Warn => tracing::warn!("{of}: {message}"),
        LogLevel::Info | LogLevel::Debug => tracing::debug!("{of}: {message}"),
        LogLevel::Trace => tracing::trace!("{of}: {message}"),
    }
}
