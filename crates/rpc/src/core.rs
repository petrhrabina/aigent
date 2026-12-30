use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use crossbeam_channel::{Receiver, Sender};
use lsp_types::{
    CancelParams, LogMessageParams, MessageType, ProgressParams,
    PublishDiagnosticsParams, ShowMessageParams, WorkspaceEdit,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::{
    RequestId, RpcError,
    dap_types::{
        self, DapId, RunDebugConfig, Scope, StackFrame, Stopped, ThreadId, Variable,
    },
    disk::DiskStamp,
    file::PathObject,
    plugin::{PluginId, VoltInfo, VoltMetadata},
    proxy::{FoundFile, SearchEnd},
    source_control::DiffInfo,
    terminal::TermId,
};

pub enum CoreRpc {
    Request(RequestId, CoreRequest),
    Notification(Box<CoreNotification>), // Box it since clippy complains
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileChanged {
    Change(String),
    /// The file has changed to what is no text.
    Unreadable,
    Delete,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(tag = "method", content = "params")]
pub enum CoreNotification {
    OpenFileChanged {
        path: PathBuf,
        content: FileChanged,
        /// What is on disk now, which `content` was read with.
        #[serde(default)]
        on_disk: Option<DiskStamp>,
    },
    OpenPaths {
        paths: Vec<PathObject>,
    },
    WorkspaceFileChange,
    /// The proxy has another text of an open file than the app, whose edits it can no longer
    /// follow. The app sends the whole text.
    TextNeeded {
        path: PathBuf,
    },
    /// All that `server` knows about a file, in place of what it has said before. What the others
    /// have said stays: each speaks of the text at the version it names.
    PublishDiagnostics {
        server: PluginId,
        diagnostics: PublishDiagnosticsParams,
    },
    ServerStatus {
        params: ServerStatusParams,
    },
    /// A plugin or a language server has started or ended, so what is asked of them has other
    /// answers now.
    ServersChanged {},
    /// A server knows more than when it was asked for the hints and the colours of its files, as after
    /// it has read the whole project.
    AskServersAgain {},
    /// A server wants files to be edited, as a part of a command that it carries out. It waits for
    /// [`ProxyNotification::EditApplied`](crate::proxy::ProxyNotification::EditApplied) with this
    /// number.
    ApplyEdit {
        id: u64,
        edit: WorkspaceEdit,
    },
    /// How far `server` is with a longer work. The tokens of two servers can be the same.
    WorkDoneProgress {
        server: PluginId,
        progress: ProgressParams,
    },
    /// A language server of the plugin `name` has ended by itself or could not start. It does not
    /// start again until [`ProxyNotification::RestartServers`](crate::proxy::ProxyNotification::RestartServers).
    ServerFailed {
        name: String,
        /// In a sentence without its full stop.
        why: String,
    },
    ShowMessage {
        title: String,
        message: ShowMessageParams,
    },
    LogMessage {
        message: LogMessageParams,
        target: String,
    },
    LspCancel {
        params: CancelParams,
    },
    VoltInstalled {
        volt: VoltMetadata,
        icon: Option<Vec<u8>>,
    },
    VoltInstalling {
        volt: VoltInfo,
        error: String,
    },
    VoltRemoved {
        volt: VoltInfo,
        only_installing: bool,
    },
    DiffInfo {
        diff: DiffInfo,
    },
    /// A file or git's index was written, so what git says of the text of a file can be another also
    /// where `DiffInfo` is the same.
    PatchesChanged {},
    /// What the search has found since the last time. `end` is in the last one, a search that was
    /// stopped has none.
    TextFound {
        search: u64,
        files: Vec<FoundFile>,
        end: Option<SearchEnd>,
    },
    UpdateTerminal {
        term_id: TermId,
        content: Vec<u8>,
    },
    TerminalLaunchFailed {
        term_id: TermId,
        error: String,
    },
    TerminalProcessId {
        term_id: TermId,
        process_id: Option<u32>,
    },
    TerminalProcessStopped {
        term_id: TermId,
        exit_code: Option<i32>,
    },
    RunInTerminal {
        config: RunDebugConfig,
    },
    Log {
        level: LogLevel,
        message: String,
        target: Option<String>,
    },
    DapStopped {
        dap_id: DapId,
        stopped: Stopped,
        stack_frames: HashMap<ThreadId, Vec<StackFrame>>,
        variables: Vec<(Scope, Vec<Variable>)>,
    },
    DapContinued {
        dap_id: DapId,
    },
    DapBreakpointsResp {
        dap_id: DapId,
        path: PathBuf,
        breakpoints: Vec<dap_types::Breakpoint>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CoreRequest {}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(tag = "method", content = "params")]
pub enum CoreResponse {}

pub trait CoreHandler {
    fn handle_notification(&mut self, rpc: CoreNotification);
    fn handle_request(&mut self, id: RequestId, rpc: CoreRequest);
}

#[derive(Clone)]
pub struct CoreRpcHandler {
    tx: Sender<CoreRpc>,
    rx: Receiver<CoreRpc>,
    id: Arc<AtomicU64>,
    #[expect(
        clippy::type_complexity,
        reason = "the type is written once, a name for it would be read only here"
    )]
    pending: Arc<Mutex<HashMap<u64, Sender<Result<CoreResponse, RpcError>>>>>,
}

impl CoreRpcHandler {
    #[must_use]
    pub fn new() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Self {
            tx,
            rx,
            id: Arc::new(AtomicU64::new(0)),
            pending: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn mainloop<H>(&self, handler: &mut H)
    where
        H: CoreHandler,
    {
        for msg in &self.rx {
            match msg {
                CoreRpc::Request(id, rpc) => {
                    handler.handle_request(id, rpc);
                }
                CoreRpc::Notification(rpc) => {
                    handler.handle_notification(*rpc);
                }
                CoreRpc::Shutdown => {
                    return;
                }
            }
        }
    }

    #[must_use]
    pub fn rx(&self) -> &Receiver<CoreRpc> {
        &self.rx
    }

    pub fn handle_response(
        &self,
        id: RequestId,
        response: Result<CoreResponse, RpcError>,
    ) {
        let tx = { self.pending.lock().remove(&id) };
        if let Some(tx) = tx
            && let Err(err) = tx.send(response)
        {
            tracing::error!("{:?}", err);
        }
    }

    /// Asks the other side and waits for the answer.
    ///
    /// # Errors
    ///
    /// What the other side has refused it with, or that it has ended without an answer.
    pub fn request(&self, request: CoreRequest) -> Result<CoreResponse, RpcError> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let id = self.id.fetch_add(1, Ordering::Relaxed);
        {
            let mut pending = self.pending.lock();
            pending.insert(id, tx);
        }
        if let Err(err) = self.tx.send(CoreRpc::Request(id, request)) {
            tracing::error!("{:?}", err);
        }
        // The sender was dropped without an answer: the error tells the caller.
        rx.recv().unwrap_or_else(|_| {
            Err(RpcError {
                code: 0,
                message: "io error".to_string(),
            })
        })
    }

    pub fn shutdown(&self) {
        if let Err(err) = self.tx.send(CoreRpc::Shutdown) {
            tracing::error!("{:?}", err);
        }
    }

    pub fn notification(&self, notification: CoreNotification) {
        if let Err(err) = self.tx.send(CoreRpc::Notification(Box::new(notification)))
        {
            tracing::error!("{:?}", err);
        }
    }

    pub fn workspace_file_change(&self) {
        self.notification(CoreNotification::WorkspaceFileChange);
    }

    pub fn diff_info(&self, diff: DiffInfo) {
        self.notification(CoreNotification::DiffInfo { diff });
    }

    pub fn patches_changed(&self) {
        self.notification(CoreNotification::PatchesChanged {});
    }

    pub fn open_file_changed(
        &self,
        path: PathBuf,
        content: FileChanged,
        on_disk: DiskStamp,
    ) {
        self.notification(CoreNotification::OpenFileChanged {
            path,
            content,
            on_disk: Some(on_disk),
        });
    }

    pub fn volt_installed(&self, volt: VoltMetadata, icon: Option<Vec<u8>>) {
        self.notification(CoreNotification::VoltInstalled { volt, icon });
    }

    pub fn volt_installing(&self, volt: VoltInfo, error: String) {
        self.notification(CoreNotification::VoltInstalling { volt, error });
    }

    pub fn volt_removed(&self, volt: VoltInfo, only_installing: bool) {
        self.notification(CoreNotification::VoltRemoved {
            volt,
            only_installing,
        });
    }

    pub fn run_in_terminal(&self, config: RunDebugConfig) {
        self.notification(CoreNotification::RunInTerminal { config });
    }

    pub fn log(&self, level: LogLevel, message: String, target: Option<String>) {
        self.notification(CoreNotification::Log {
            level,
            message,
            target,
        });
    }

    pub fn text_needed(&self, path: PathBuf) {
        self.notification(CoreNotification::TextNeeded { path });
    }

    pub fn publish_diagnostics(
        &self,
        server: PluginId,
        diagnostics: PublishDiagnosticsParams,
    ) {
        self.notification(CoreNotification::PublishDiagnostics {
            server,
            diagnostics,
        });
    }

    pub fn server_status(&self, params: ServerStatusParams) {
        self.notification(CoreNotification::ServerStatus { params });
    }

    pub fn servers_changed(&self) {
        self.notification(CoreNotification::ServersChanged {});
    }

    pub fn work_done_progress(&self, server: PluginId, progress: ProgressParams) {
        self.notification(CoreNotification::WorkDoneProgress { server, progress });
    }

    pub fn server_failed(&self, name: String, why: String) {
        self.notification(CoreNotification::ServerFailed { name, why });
    }

    pub fn show_message(&self, title: String, message: ShowMessageParams) {
        self.notification(CoreNotification::ShowMessage { title, message });
    }

    pub fn show_error(&self, title: &str, message: String) {
        let typ = MessageType::ERROR;
        self.show_message(title.to_string(), ShowMessageParams { typ, message });
    }

    pub fn log_message(&self, message: LogMessageParams, target: String) {
        self.notification(CoreNotification::LogMessage { message, target });
    }

    pub fn ask_servers_again(&self) {
        self.notification(CoreNotification::AskServersAgain {});
    }

    pub fn apply_edit(&self, id: u64, edit: WorkspaceEdit) {
        self.notification(CoreNotification::ApplyEdit { id, edit });
    }

    pub fn cancel(&self, params: CancelParams) {
        self.notification(CoreNotification::LspCancel { params });
    }

    pub fn terminal_process_id(&self, term_id: TermId, process_id: Option<u32>) {
        self.notification(CoreNotification::TerminalProcessId {
            term_id,
            process_id,
        });
    }

    pub fn terminal_process_stopped(&self, term_id: TermId, exit_code: Option<i32>) {
        self.notification(CoreNotification::TerminalProcessStopped {
            term_id,
            exit_code,
        });
    }

    pub fn terminal_launch_failed(&self, term_id: TermId, error: String) {
        self.notification(CoreNotification::TerminalLaunchFailed { term_id, error });
    }

    pub fn update_terminal(&self, term_id: TermId, content: Vec<u8>) {
        self.notification(CoreNotification::UpdateTerminal { term_id, content });
    }

    pub fn dap_stopped(
        &self,
        dap_id: DapId,
        stopped: Stopped,
        stack_frames: HashMap<ThreadId, Vec<StackFrame>>,
        variables: Vec<(Scope, Vec<Variable>)>,
    ) {
        self.notification(CoreNotification::DapStopped {
            dap_id,
            stopped,
            stack_frames,
            variables,
        });
    }

    pub fn dap_continued(&self, dap_id: DapId) {
        self.notification(CoreNotification::DapContinued { dap_id });
    }

    pub fn dap_breakpoints_resp(
        &self,
        dap_id: DapId,
        path: PathBuf,
        breakpoints: Vec<dap_types::Breakpoint>,
    ) {
        self.notification(CoreNotification::DapBreakpointsResp {
            dap_id,
            path,
            breakpoints,
        });
    }
}

impl Default for CoreRpcHandler {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LogLevel {
    Info = 0,
    Warn = 1,
    Error = 2,
    Debug = 3,
    Trace = 4,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ServerStatusParams {
    health: String,
    quiescent: bool,
    pub message: Option<String>,
}

impl ServerStatusParams {
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.health.as_str() == "ok"
    }

    #[must_use]
    pub fn is_warning(&self) -> bool {
        self.health.as_str() == "warning"
    }
}
