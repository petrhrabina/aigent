//! What a proxy says by itself, taken apart in one place.

use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ::proxy::worktrees::{self, Found};
use crossbeam_channel::Sender;
use domain::{
    BackendEvent, EventSender, FileDiagnostics, FileMatches, LineMatch, SearchEnd,
    SearchId, ServerWork, TerminalOutput,
};
use lsp_types::{
    MessageType, NumberOrString, ProgressParams, ProgressParamsValue,
    PublishDiagnosticsParams, WorkspaceEdit,
};
use parking_lot::Mutex;
use rpc::{
    RequestId,
    core::{CoreHandler, CoreNotification, CoreRequest, LogLevel},
    plugin::PluginId,
    proxy::{self, FoundFile, FoundLine, ProxyNotification, ProxyRpcHandler},
    source_control::DiffInfo,
    terminal::TermId,
};

use crate::language_server;
use crate::terminal_output::Terminals;

/// The state of git as the proxy told it last, `None` before the first time.
pub(crate) type KnownGit = Arc<Mutex<Option<DiffInfo>>>;

/// Runs on a thread of its own and turns the notifications of one proxy into events of the domain.
pub(crate) struct Reader {
    cwd: PathBuf,
    events: EventSender,
    git: KnownGit,
    /// For the answers to what it asks.
    proxy: ProxyRpcHandler,
    /// Dropped once the state of git is known, which wakes who waits for it.
    telling: Option<Sender<Infallible>>,
    terminals: Terminals,
    /// What the servers are at, and the files that each has said something of. It ends with them.
    works: HashMap<(u64, String), ServerWork>,
    marked: HashSet<(u64, String)>,
    /// Those the window could be told of last.
    worktrees: Vec<Found>,
}

impl Drop for Reader {
    fn drop(&mut self) {
        for (server, path) in std::mem::take(&mut self.marked) {
            let nothing = FileDiagnostics {
                cwd: self.cwd.clone(),
                path,
                server,
                revision: None,
                items: Vec::new().into(),
            };
            self.events.send(&BackendEvent::Diagnostics(nothing));
        }
        for (id, _) in std::mem::take(&mut self.works) {
            self.tell_work(id, None);
        }
        // Nothing more comes from them, and who reads one is to know.
        self.terminals.lock().clear();
    }
}

impl Reader {
    pub fn new(
        cwd: PathBuf,
        events: EventSender,
        git: KnownGit,
        proxy: ProxyRpcHandler,
        telling: Sender<Infallible>,
        terminals: Terminals,
    ) -> Self {
        Self {
            worktrees: worktrees_of(&cwd),
            cwd,
            events,
            git,
            proxy,
            telling: Some(telling),
            terminals,
            works: HashMap::new(),
            marked: HashSet::new(),
        }
    }

    fn tell_work(&self, id: (u64, String), work: Option<ServerWork>) {
        let cwd = self.cwd.clone();
        self.events
            .send(&BackendEvent::ServerWork { cwd, id, work });
    }

    /// Whatever has changed in the repository or among the files, a worktree can have come or gone.
    fn look_at_worktrees(&mut self) {
        let now = worktrees_of(&self.cwd);
        if now != self.worktrees {
            self.worktrees = now;
            self.events.send(&BackendEvent::WorktreesChanged {
                cwd: self.cwd.clone(),
            });
        }
    }

    fn on_diagnostics(
        &mut self,
        server: PluginId,
        diagnostics: PublishDiagnosticsParams,
    ) {
        let diagnostics =
            language_server::diagnostics_of(&self.cwd, server, diagnostics);
        if let Some(diagnostics) = diagnostics {
            let file = (diagnostics.server, diagnostics.path.clone());
            if diagnostics.items.is_empty() {
                self.marked.remove(&file)
            } else {
                self.marked.insert(file)
            };
            self.events.send(&BackendEvent::Diagnostics(diagnostics));
        }
    }

    fn on_progress(&mut self, server: PluginId, progress: ProgressParams) {
        let token = match progress.token {
            NumberOrString::Number(number) => number.to_string(),
            NumberOrString::String(text) => text,
        };
        let ProgressParamsValue::WorkDone(told) = progress.value;
        let id = (server.0, token);
        let work = language_server::work(self.works.get(&id), told);
        match &work {
            Some(work) => self.works.insert(id.clone(), work.clone()),
            None => self.works.remove(&id),
        };
        self.tell_work(id, work);
    }

    fn on_edit(&self, id: u64, edit: WorkspaceEdit) {
        match language_server::files_edit(&self.cwd, edit) {
            Ok(edit) => self.events.send(&BackendEvent::EditAsked {
                cwd: self.cwd.clone(),
                id,
                edit,
            }),
            Err(error) => {
                tracing::warn!(?error, "an edit of a server is refused");
                let failure = Some("it is not only in files".to_string());
                self.proxy
                    .notification(ProxyNotification::EditApplied { id, failure });
            }
        }
    }

    /// The last that a terminal says.
    fn terminal_ended(&self, id: TermId, end: TerminalOutput) {
        if let Some(terminal) = self.terminals.lock().remove(&id) {
            terminal.tell(end);
        }
    }
}

fn worktrees_of(cwd: &Path) -> Vec<Found> {
    worktrees::list(cwd).unwrap_or_else(|error| {
        // Who asks for the list gets the error, here it is only not told that it has changed.
        tracing::debug!("the worktrees are not known: {}", error.message);
        Vec::new()
    })
}

impl CoreHandler for Reader {
    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each message, and all it does is to pass it on"
    )]
    fn handle_notification(&mut self, notification: CoreNotification) {
        let cwd = || self.cwd.clone();
        match notification {
            CoreNotification::WorkspaceFileChange => {
                self.events.send(&BackendEvent::FilesChanged { cwd: cwd() });
                self.look_at_worktrees();
            }
            CoreNotification::DiffInfo { diff } => {
                *self.git.lock() = Some(diff);
                self.telling = None;
                self.events.send(&BackendEvent::GitChanged { cwd: cwd() });
            }
            CoreNotification::PatchesChanged {} => {
                self.events
                    .send(&BackendEvent::PatchesChanged { cwd: cwd() });
                self.look_at_worktrees();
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
            } => log(&level, target.as_deref(), &message),

            CoreNotification::PublishDiagnostics {
                server,
                diagnostics,
            } => {
                self.on_diagnostics(server, diagnostics);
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

            CoreNotification::UpdateTerminal { term_id, content } => {
                if let Some(terminal) = self.terminals.lock().get(&term_id) {
                    terminal.tell(TerminalOutput::Bytes(content));
                }
            }
            CoreNotification::TerminalProcessId {
                term_id,
                process_id,
            } => {
                let terminals = self.terminals.lock();
                if let (Some(terminal), Some(pid)) =
                    (terminals.get(&term_id), process_id)
                {
                    terminal.started(pid);
                }
            }
            CoreNotification::TerminalProcessStopped { term_id, exit_code } => {
                self.terminal_ended(term_id, TerminalOutput::Ended(exit_code));
            }
            CoreNotification::TerminalLaunchFailed { term_id, error } => {
                self.terminal_ended(term_id, TerminalOutput::Failed(error));
            }
            CoreNotification::ServersChanged {} => {
                self.events
                    .send(&BackendEvent::ServersChanged { cwd: cwd() });
            }
            CoreNotification::WorkDoneProgress { server, progress } => {
                self.on_progress(server, progress);
            }
            CoreNotification::ServerFailed { name, why } => {
                let cwd = cwd();
                self.events
                    .send(&BackendEvent::ServerFailed { cwd, name, why });
            }
            CoreNotification::AskServersAgain {} => {
                self.events
                    .send(&BackendEvent::ServersKnowMore { cwd: cwd() });
            }
            CoreNotification::ApplyEdit { id, edit } => self.on_edit(id, edit),

            // Nothing in the window reads these yet, each comes with its phase of docs/plan.md.
            // They are named so that a new one has to be thought of.
            CoreNotification::OpenPaths { .. }
            | CoreNotification::ServerStatus { .. }
            | CoreNotification::LspCancel { .. }
            | CoreNotification::VoltInstalled { .. }
            | CoreNotification::VoltInstalling { .. }
            | CoreNotification::VoltRemoved { .. }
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

fn log(level: &LogLevel, of: Option<&str>, message: &str) {
    let of = of.unwrap_or("the proxy");
    match level {
        LogLevel::Error => tracing::error!("{of}: {message}"),
        LogLevel::Warn => tracing::warn!("{of}: {message}"),
        LogLevel::Info | LogLevel::Debug => tracing::debug!("{of}: {message}"),
        LogLevel::Trace => tracing::trace!("{of}: {message}"),
    }
}
