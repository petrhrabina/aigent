//! What a proxy says by itself, taken apart in one place.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use ::proxy::worktrees::{self, Found};
use domain::{
    BackendEvent, EventSender, FileDiagnostics, FileMatches, LineMatch, SearchEnd,
    SearchId, ServerWork,
};
use lsp_types::{
    NumberOrString, ProgressParams, ProgressParamsValue, PublishDiagnosticsParams,
    WorkspaceEdit,
};
use root::{Line, Listener};
use rpc::{
    core::CoreNotification,
    plugin::PluginId,
    proxy::{self, FoundFile, FoundLine, ProxyNotification},
};

use crate::language_server;

/// Turns what one proxy says by itself into events of the domain.
pub(crate) struct Reader {
    cwd: PathBuf,
    events: EventSender,
    /// For the answers to what it asks.
    line: Line,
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
    }
}

impl Reader {
    pub fn new(cwd: PathBuf, events: EventSender, line: Line) -> Self {
        Self {
            worktrees: worktrees_of(&cwd),
            cwd,
            events,
            line,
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
                self.line
                    .tell(ProxyNotification::EditApplied { id, failure });
            }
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

impl Listener for Reader {
    fn hear(&mut self, message: &CoreNotification) {
        let cwd = || self.cwd.clone();
        match message {
            CoreNotification::WorkspaceFileChange => {
                self.events.send(&BackendEvent::FilesChanged { cwd: cwd() });
                self.look_at_worktrees();
            }
            CoreNotification::DiffInfo { .. } => {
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
                let found = found(&self.cwd, *number, files.clone(), end.clone());
                self.events.send(&found);
            }

            CoreNotification::PublishDiagnostics {
                server,
                diagnostics,
            } => {
                self.on_diagnostics(*server, diagnostics.clone());
            }
            CoreNotification::TextNeeded { path } => {
                self.events.send(&BackendEvent::DocumentOutOfStep {
                    cwd: cwd(),
                    path: language_server::path_from(&self.cwd, path),
                });
            }

            CoreNotification::OpenFileChanged { path, .. } => {
                self.events.send(&BackendEvent::DocumentFileChanged {
                    cwd: cwd(),
                    path: language_server::path_from(&self.cwd, path),
                });
            }

            CoreNotification::ServersChanged {} => {
                self.events
                    .send(&BackendEvent::ServersChanged { cwd: cwd() });
            }
            CoreNotification::WorkDoneProgress { server, progress } => {
                self.on_progress(*server, progress.clone());
            }
            CoreNotification::ServerFailed { name, why } => {
                let cwd = cwd();
                self.events.send(&BackendEvent::ServerFailed {
                    cwd,
                    name: name.clone(),
                    why: why.clone(),
                });
            }
            CoreNotification::AskServersAgain {} => {
                self.events
                    .send(&BackendEvent::ServersKnowMore { cwd: cwd() });
            }
            CoreNotification::ApplyEdit { id, edit } => {
                self.on_edit(*id, edit.clone());
            }

            // Nothing in the window reads these yet, each comes with its phase of docs/plan.md.
            // They are named so that a new one has to be thought of. The terminals and the journal have
            // their own listeners.
            CoreNotification::ShowMessage { .. }
            | CoreNotification::LogMessage { .. }
            | CoreNotification::Log { .. }
            | CoreNotification::UpdateTerminal { .. }
            | CoreNotification::TerminalProcessId { .. }
            | CoreNotification::TerminalProcessStopped { .. }
            | CoreNotification::TerminalLaunchFailed { .. } => {}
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
