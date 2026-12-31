//! One language server as a process, from its start to its end.

use std::{
    io::{BufRead, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use crate::{
    answers::Coloured,
    ids::{PluginId, VoltID},
    refusal::RpcError,
    said::Sayer,
};
use anyhow::{Context as _, Result, anyhow};
use crossbeam_channel::{Receiver, Sender, select};
use floem_rope::Rope;
use jsonrpc_lite::{Id, JsonRpc, Params};
use lsp_types::{
    ClientInfo, DocumentSelector, InitializeParams, InitializeResult,
    InitializedParams, SemanticTokens, TextDocumentIdentifier, TraceValue, Url,
    WorkDoneProgressParams, WorkspaceFolder,
    notification::{Exit, Initialized, Notification},
    request::{Initialize, Request},
};
use parking_lot::{Condvar, Mutex};
use process::Environment;
use serde_json::Value;

use crate::{
    ServersRpc, client_capabilities,
    document_change::DocumentChange,
    host::PluginHostHandler,
    psp::{
        PluginHandlerNotification, PluginServerHandler, PluginServerRpc,
        PluginServerRpcHandler, ResponseSender, RpcCallback, STOPPED_EARLY,
        handle_plugin_server_message, reason, without_message,
    },
    requests::ServerToStart,
};

const HEADER_CONTENT_LENGTH: &str = "content-length";
const HEADER_CONTENT_TYPE: &str = "content-type";

/// How long a server may take to answer `shutdown`, and then to end by itself. One that does not
/// listen is killed.
const TO_LET_GO: Duration = Duration::from_secs(2);
const TO_EXIT: Duration = Duration::from_secs(1);

/// How many processes of servers there are.
static RUNNING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// Waits until all language servers have ended, but not for longer than `limit`. Returns whether
/// they have. Somebody has to have told them to.
#[must_use]
pub fn wait_for_servers(limit: Duration) -> bool {
    let (running, has_changed) = &RUNNING;
    let end = Instant::now() + limit;
    let mut running = running.lock();
    while *running > 0 {
        if has_changed.wait_until(&mut running, end).timed_out() {
            return *running == 0;
        }
    }
    true
}

/// Counts one process of a server from its start to its drop.
struct Counted(Child);

impl Counted {
    fn new(process: Child) -> Self {
        *RUNNING.0.lock() += 1;
        Self(process)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        *RUNNING.0.lock() -= 1;
        RUNNING.1.notify_all();
    }
}

pub(crate) struct LspClient {
    plugin_rpc: ServersRpc,
    server_rpc: PluginServerRpcHandler,
    process: Counted,
    /// It has answered `initialize`, so it knows of `shutdown` too.
    is_ready: bool,
    workspace: Option<PathBuf>,
    host: PluginHostHandler,
    options: Option<Value>,
    /// Takes whether the server has answered `initialize`, or why not.
    started: Sender<Result<()>>,
}

impl PluginServerHandler for LspClient {
    fn method_registered(&mut self, method: &str) -> bool {
        self.host.method_registered(method)
    }

    fn document_supported(
        &mut self,
        language_id: Option<&str>,
        path: Option<&Path>,
    ) -> bool {
        self.host.document_supported(language_id, path)
    }

    fn handle_handler_notification(
        &mut self,
        notification: PluginHandlerNotification,
    ) {
        use PluginHandlerNotification::{
            Initialize, InitializeResult, Shutdown, SpawnedPluginFailed,
            SpawnedPluginLoaded, Stopped,
        };
        match notification {
            Initialize => {
                self.initialize();
            }
            InitializeResult(result) => {
                self.host.server_capabilities = result.capabilities;
            }
            Shutdown => {
                self.shutdown();
            }
            // A server starts no other, and of its own end the reader of its output tells.
            SpawnedPluginLoaded { .. }
            | SpawnedPluginFailed { .. }
            | Stopped { .. } => {}
        }
    }

    fn handle_host_request(
        &mut self,
        id: Id,
        method: String,
        params: Params,
        resp: ResponseSender,
    ) {
        self.host.handle_request(id, &method, params, &resp);
    }

    fn handle_host_notification(
        &mut self,
        method: String,
        params: Params,
        from: String,
    ) {
        if let Err(err) = self.host.handle_notification(&method, params, from) {
            tracing::error!("{:?}", err);
        }
    }

    fn handle_did_save_text_document(
        &self,
        language_id: String,
        path: PathBuf,
        text_document: TextDocumentIdentifier,
        text: floem_rope::Rope,
    ) {
        self.host.handle_did_save_text_document(
            language_id,
            path,
            text_document,
            &text,
        );
    }

    fn handle_did_change_text_document(&mut self, change: &DocumentChange) {
        self.host.handle_did_change_text_document(change);
    }

    fn format_semantic_tokens(
        &self,
        tokens: SemanticTokens,
        text: Rope,
        f: Box<dyn RpcCallback<Vec<Coloured>, RpcError>>,
    ) {
        self.host.format_semantic_tokens(&tokens, &text, f);
    }
}

/// Makes the file of a server one that can be run.
fn make_executable(path: &Path) {
    match Environment::inherited()
        .command("chmod")
        .arg("+x")
        .arg(path)
        .output()
    {
        Ok(output) if !output.status.success() => {
            // The server may be executable already: starting it tells.
            tracing::warn!(
                "making the language server {path:?} executable failed \
                 ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim_end()
            );
        }
        Ok(_) => {}
        Err(err) => {
            tracing::warn!(
                "running chmod to make the language server {path:?} \
                 executable failed: {err:#}"
            );
        }
    }
}

/// Writes what comes to the input of the server until its end.
fn write_messages(
    stdin: ChildStdin,
    messages: Receiver<JsonRpc>,
    written_to: &str,
    stop_flag: &AtomicBool,
) {
    let mut writer = BufWriter::new(stdin);
    for msg in messages {
        let is_last = msg.get_method() == Some(Exit::METHOD);
        let method = msg.get_method().unwrap_or("an answer").to_string();
        match serde_json::to_string(&msg) {
            Ok(msg) => {
                // The text of a file must not get to the log.
                tracing::debug!(
                    "{written_to} is sent {method}, {} bytes",
                    msg.len()
                );
                let msg = format!("Content-Length: {}\r\n\r\n{}", msg.len(), msg);
                // A server that has stopped takes its input along: that is the
                // server's failure, which the reading thread reports.
                if let Err(err) = writer
                    .write_all(msg.as_bytes())
                    .and_then(|()| writer.flush())
                {
                    let text = format!(
                        "writing a message to the language server \
                         {written_to} failed: {err:#}"
                    );
                    // One that was asked to stop can be gone before it reads all.
                    if stop_flag.load(Ordering::SeqCst) {
                        tracing::debug!("{text}");
                    } else {
                        tracing::warn!("{text}");
                    }
                }
            }
            Err(err) => {
                // Lapce built the message itself, so this is a bug of Lapce.
                tracing::error!(
                    "a message for the language server {written_to} could \
                     not be serialized and is dropped: {err:#}"
                );
            }
        }
        // The end of its input tells the server the same once more.
        if is_last {
            break;
        }
    }
}

/// What the thread needs that reads the output of a server.
struct Read {
    server: String,
    server_rpc: PluginServerRpcHandler,
    catalog_rpc: ServersRpc,
    volt_id: VoltID,
    name: String,
    answers: Sender<JsonRpc>,
}

impl Read {
    /// Hands over what the server says until its end.
    fn messages(&self, stdout: ChildStdout) {
        let mut reader = Box::new(BufReader::new(stdout));
        loop {
            match read_message(&mut reader) {
                Ok(message_str) => {
                    // Its host waits for its end and answers nothing, so who waited for that
                    // would not read that it is let go.
                    if self.server_rpc.stop_was_asked()
                        && matches!(
                            JsonRpc::parse(&message_str),
                            Ok(JsonRpc::Request(_))
                        )
                    {
                        continue;
                    }
                    if let Some(resp) = handle_plugin_server_message(
                        &self.server_rpc,
                        &message_str,
                        &self.name,
                    ) && let Err(err) = self.answers.send(resp)
                    {
                        // The writing thread ends once the server is asked to
                        // shut down, and takes the receiver along.
                        tracing::debug!(
                            "an answer to the language server {} is \
                                 dropped, it is shutting down: {err}",
                            self.server
                        );
                    }
                }
                Err(err) => {
                    // A server that Lapce asked to stop has stopped as it should.
                    let level = if self.server_rpc.stop_was_asked() {
                        crate::said::LogLevel::Info
                    } else {
                        crate::said::LogLevel::Error
                    };
                    self.catalog_rpc.sayer.log(
                        level,
                        format!("lsp server {} stopped! ({err:#})", self.server),
                        Some(format!(
                            "lsp::client::{}::{}::stopped",
                            self.volt_id.author, self.volt_id.name
                        )),
                    );
                    self.server_rpc.end_io();
                    let server = self.server_rpc.plugin_id;
                    if let Err(err) = self.catalog_rpc.server_stopped(server) {
                        // The catalog has ended, as it does when Lapce closes: there
                        // is no one left to tell.
                        tracing::debug!("{:?}", err);
                    }
                    return;
                }
            }
        }
    }
}

/// Logs what the server writes to its standard error until its end.
fn log_errors(stderr: ChildStderr, sayer: &Sayer, volt_id: &VoltID) {
    let mut reader = Box::new(BufReader::new(stderr));
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(n) => {
                if n == 0 {
                    return;
                }
                sayer.log(
                    crate::said::LogLevel::Trace,
                    without_message(line.trim_end()).into_owned(),
                    Some(format!(
                        "lsp::client::{}::{}::stderr",
                        volt_id.author, volt_id.name
                    )),
                );
            }
            Err(err) => {
                // Text that is not UTF-8 ends here too: what the server writes
                // after it is not logged.
                tracing::warn!(
                    "reading the standard error of the language server of \
                     {volt_id} failed, the rest of it is not \
                     logged: {err:#}"
                );
                return;
            }
        }
    }
}

impl LspClient {
    /// Returns once the server has started or could not. One that is still starting when
    /// `spawner_ended` disconnects is ended.
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    fn new(
        plugin_rpc: ServersRpc,
        document_selector: &DocumentSelector,
        workspace: Option<PathBuf>,
        volt_id: VoltID,
        volt_display_name: String,
        spawned_by: Option<PluginId>,
        plugin_id: Option<PluginId>,
        pwd: Option<PathBuf>,
        server_uri: &Url,
        args: &[String],
        options: Option<Value>,
        started: Sender<Result<()>>,
    ) -> Result<Self> {
        let server = match server_uri.scheme() {
            "file" => {
                let path = server_uri
                    .to_file_path()
                    .map_err(|()| anyhow!("not a path of this computer"))?;
                make_executable(&path);
                path.to_str()
                    .ok_or_else(|| anyhow!("its path is not text"))?
                    .to_string()
            }
            "urn" => server_uri.path().to_string(),
            _ => return Err(anyhow!("uri not supported")),
        };

        let process = Self::process(
            workspace.as_ref(),
            &server,
            args,
            &plugin_rpc.environment,
        )?;
        let mut process = Counted::new(process);
        let stdin = process.0.stdin.take().context("the server has no input")?;
        let stdout = process
            .0
            .stdout
            .take()
            .context("the server has no output")?;
        let stderr = process
            .0
            .stderr
            .take()
            .context("the server has no error output")?;

        let (io_tx, io_rx) = crossbeam_channel::unbounded();
        let server_rpc = PluginServerRpcHandler::new(
            volt_id.clone(),
            spawned_by,
            plugin_id,
            io_tx.clone(),
        );
        let written_to = server.clone();
        let stop_flag = server_rpc.stop_flag();
        thread::spawn(move || write_messages(stdin, io_rx, &written_to, &stop_flag));

        let read = Read {
            server,
            server_rpc: server_rpc.clone(),
            catalog_rpc: plugin_rpc.clone(),
            volt_id: volt_id.clone(),
            name: volt_display_name.clone(),
            answers: io_tx,
        };
        thread::spawn(move || read.messages(stdout));

        let sayer = plugin_rpc.sayer.clone();
        let volt_id_closure = volt_id.clone();
        thread::spawn(move || log_errors(stderr, &sayer, &volt_id_closure));

        let host = PluginHostHandler::new(
            workspace.clone(),
            pwd,
            volt_id,
            volt_display_name,
            document_selector,
            plugin_rpc.sayer.clone(),
            server_rpc.clone(),
            plugin_rpc.clone(),
        );

        Ok(Self {
            plugin_rpc,
            server_rpc,
            process,
            is_ready: false,
            workspace,
            host,
            options,
            started,
        })
    }

    /// Returns once the server has started or could not. One that is still starting when
    /// `spawner_ended` disconnects is ended.
    ///
    /// # Errors
    ///
    /// Fails when the server does not start or does not answer `initialize`, and when the plugin
    /// that starts it has ended.
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    pub(crate) fn start(
        plugin_rpc: ServersRpc,
        document_selector: &DocumentSelector,
        workspace: Option<PathBuf>,
        volt_id: VoltID,
        volt_display_name: String,
        spawned_by: Option<PluginId>,
        plugin_id: Option<PluginId>,
        pwd: Option<PathBuf>,
        server_uri: &Url,
        args: &[String],
        options: Option<Value>,
        spawner_ended: &Receiver<()>,
    ) -> Result<()> {
        let (started_tx, started) = crossbeam_channel::bounded(1);
        let mut lsp = Self::new(
            plugin_rpc,
            document_selector,
            workspace,
            volt_id,
            volt_display_name,
            spawned_by,
            plugin_id,
            pwd,
            server_uri,
            args,
            options,
            started_tx,
        )?;

        let server_rpc = lsp.server_rpc.clone();
        let rpc = server_rpc.clone();
        thread::spawn(move || {
            rpc.mainloop(&mut lsp);
        });
        select! {
            recv(started) -> result => result?,
            recv(spawner_ended) -> _ => {
                // The main loop waits for the answer to `initialize`, and ends the server for
                // the error it is given.
                server_rpc.end_io();
                Err(anyhow!("the plugin has ended"))
            }
        }
    }

    fn initialize(&mut self) {
        let root_uri = self.workspace.as_deref().and_then(crate::workspace_uri);
        #[expect(
            deprecated,
            reason = "the struct of the protocol has the old fields and has to be filled whole"
        )]
        let params = InitializeParams {
            process_id: Some(std::process::id()),
            root_uri: root_uri.clone(),
            initialization_options: self.options.clone(),
            capabilities: client_capabilities(),
            trace: Some(TraceValue::Verbose),
            workspace_folders: root_uri.map(|uri| {
                vec![WorkspaceFolder {
                    name: uri.as_str().to_string(),
                    uri,
                }]
            }),
            client_info: Some(ClientInfo {
                name: meta::NAME.to_owned(),
                version: Some(meta::VERSION.to_owned()),
            }),
            locale: None,
            root_path: None,
            work_done_progress_params: WorkDoneProgressParams::default(),
        };
        let answer = self.server_rpc.server_request(
            Initialize::METHOD,
            params,
            None,
            None,
            false,
        );
        let result = match answer {
            Ok(value) => serde_json::from_value::<InitializeResult>(value)
                .map_err(|err| anyhow!("its first answer is wrong: {err}")),
            Err(err) if err.message == RpcError::HAS_STOPPED => {
                Err(anyhow!(STOPPED_EARLY))
            }
            Err(err) => Err(anyhow!(err.message)),
        };
        match result {
            Ok(result) => {
                self.is_ready = true;
                self.host.server_capabilities = result.capabilities;
                self.host.tell_abilities();
                self.server_rpc.set_initialized();
                self.server_rpc.server_notification(
                    Initialized::METHOD,
                    InitializedParams {},
                    None,
                    None,
                    false,
                );
                if let Err(err) = self
                    .plugin_rpc
                    .plugin_server_loaded(self.server_rpc.clone())
                {
                    // The catalog has ended, as it does when Lapce closes: the server
                    // has no one to serve.
                    tracing::debug!(
                        "the language server of {} is ended, the plugin catalog is \
                         gone: {err:#}",
                        self.server_rpc.volt_id
                    );
                    self.server_rpc.shutdown();
                    self.shutdown();
                }
                if self.started.send(Ok(())).is_err() {
                    // `start` returned without this answer because the plugin that
                    // spawned the server ended, and has ended the server's I/O.
                    tracing::debug!(
                        "the language server of {} started after its spawner ended",
                        self.server_rpc.volt_id
                    );
                }
            }
            Err(err) => {
                self.server_rpc.shutdown();
                self.shutdown();
                if let Err(unsent) = self.started.send(Err(err)) {
                    // `start` returned without this answer because the plugin that
                    // spawned the server ended: it has reported that itself.
                    if let Err(err) = unsent.into_inner() {
                        tracing::debug!(
                            "the language server of {} did not start, after its \
                             spawner ended: {err:#}",
                            self.server_rpc.volt_id
                        );
                    }
                }
            }
        }
        //     move |result| {
        //         if let Ok(value) = result {
        //             let result: InitializeResult =
        //                 serde_json::from_value(value).unwrap();
        //             server_rpc.handle_rpc(PluginServerRpc::Handler(
        //                 PluginHandlerNotification::InitializeDone(result),
        //             ));
        //         }
        //     },
        // );
    }

    /// Ends the process: by the protocol when it listens, or else by force. The server was asked
    /// to let go already, see [`PluginServerRpcHandler::shutdown`].
    fn shutdown(&mut self) {
        if self.is_ready && self.server_rpc.is_let_go(Instant::now() + TO_LET_GO) {
            self.server_rpc.server_notification(
                Exit::METHOD,
                Value::Null,
                None,
                None,
                false,
            );
            if self.has_exited_by(Instant::now() + TO_EXIT) {
                return;
            }
        }
        tracing::debug!(
            "the language server of {} is killed",
            self.server_rpc.volt_id
        );
        let process = &mut self.process.0;
        if let Err(err) = process.kill() {
            tracing::warn!(
                "the language server of {} could not be killed: {err:#}",
                self.server_rpc.volt_id
            );
        }
        if let Err(err) = process.wait() {
            tracing::warn!(
                "waiting for the language server of {} to exit failed: {err:#}",
                self.server_rpc.volt_id
            );
        }
    }

    /// The system tells of the end of a process only who asks.
    fn has_exited_by(&mut self, end: Instant) -> bool {
        loop {
            match self.process.0.try_wait() {
                Ok(Some(_)) => return true,
                Ok(None) if Instant::now() < end => {
                    thread::sleep(Duration::from_millis(10));
                }
                Ok(None) => return false,
                Err(err) => {
                    tracing::warn!(
                        "whether the language server of {} has ended is not \
                         known: {err:#}",
                        self.server_rpc.volt_id
                    );
                    return false;
                }
            }
        }
    }

    fn process(
        workspace: Option<&PathBuf>,
        server: &str,
        args: &[String],
        environment: &Environment,
    ) -> Result<Child> {
        let mut process = environment.command(server);
        if let Some(workspace) = workspace {
            process.current_dir(workspace);
        }

        process.args(args);

        let child = process
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        Ok(child)
    }
}

/// Starts the server, on a thread of its own, and tells who wants it if it does not start.
pub(crate) fn start_or_tell(rpc: ServersRpc, server: ServerToStart) {
    let ServerToStart {
        params,
        workspace,
        volt_id,
        volt_display_name,
        spawner,
        plugin_id,
        pwd,
        spawner_ended,
    } = server;
    thread::spawn(move || {
        if let Err(err) = LspClient::start(
            rpc,
            &params.document_selector,
            workspace,
            volt_id,
            volt_display_name,
            Some(spawner.plugin_id),
            Some(plugin_id),
            pwd,
            &params.server_uri,
            &params.server_args,
            params.options,
            &spawner_ended,
        ) {
            // One that was given up with its plugin has not failed.
            if spawner.stop_was_asked() {
                tracing::debug!("{err:?}");
            } else {
                tracing::error!("{err:?}");
            }
            spawner.handle_rpc(PluginServerRpc::Handler(
                PluginHandlerNotification::SpawnedPluginFailed {
                    plugin_id,
                    why: reason(&err),
                },
            ));
        }
    });
}

pub(crate) enum LspHeader {
    ContentType,
    ContentLength(usize),
}

fn parse_header(s: &str) -> Result<LspHeader> {
    let split: Vec<String> =
        s.splitn(2, ": ").map(|s| s.trim().to_lowercase()).collect();
    if split.len() != 2 {
        return Err(anyhow!("Malformed"));
    }
    match split[0].as_ref() {
        HEADER_CONTENT_TYPE => Ok(LspHeader::ContentType),
        HEADER_CONTENT_LENGTH => {
            Ok(LspHeader::ContentLength(split[1].parse::<usize>()?))
        }
        _ => Err(anyhow!("Unknown parse error occurred")),
    }
}

pub(crate) fn read_message<T: BufRead>(reader: &mut T) -> Result<String> {
    let mut buffer = String::new();
    let mut content_length: Option<usize> = None;

    loop {
        buffer.clear();
        if reader.read_line(&mut buffer)? == 0 {
            return Err(anyhow!("it closed its output"));
        }
        match &buffer {
            s if s.trim().is_empty() => break,
            s => match parse_header(s)? {
                LspHeader::ContentLength(len) => content_length = Some(len),
                LspHeader::ContentType => (),
            },
        }
    }

    let content_length = content_length
        .ok_or_else(|| anyhow!("missing content-length header: {buffer}"))?;

    let mut body_buffer = vec![0; content_length];
    reader.read_exact(&mut body_buffer)?;

    let body = String::from_utf8(body_buffer)?;
    Ok(body)
}

#[cfg(test)]
mod tests {
    use std::io::BufReader;

    use super::read_message;

    #[test]
    fn a_message_is_read_by_its_length() {
        let input = "Content-Length: 2\r\n\r\n{}Content-Length: 4\r\n\r\nnull";
        let mut reader = BufReader::new(input.as_bytes());
        assert_eq!(read_message(&mut reader).unwrap(), "{}");
        assert_eq!(read_message(&mut reader).unwrap(), "null");
    }

    /// A server that has ended is told apart from one that writes a message without a length.
    #[test]
    fn the_end_of_a_servers_output_is_named_as_that() {
        let mut ended = BufReader::new("".as_bytes());
        let err = read_message(&mut ended).unwrap_err().to_string();
        assert_eq!(err, "it closed its output");

        let mut no_length = BufReader::new("\r\n{}".as_bytes());
        let err = read_message(&mut no_length).unwrap_err().to_string();
        assert!(err.starts_with("missing content-length header"), "{err}");
    }
}
