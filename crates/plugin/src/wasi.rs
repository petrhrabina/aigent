//! A plugin as a program in WASM: where it is on the disk, its start, and the messages with it.

mod pipe;
#[cfg(test)]
pub mod tests;

use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    process,
    sync::mpsc::{self, Sender},
    thread,
};

use anyhow::{Result, anyhow};
use crossbeam_channel::Receiver;
use floem_rope::Rope;
use jsonrpc_lite::{Id, JsonRpc, Params};
use lsp_types::{
    DocumentFilter, InitializeParams, InitializedParams, MessageType,
    ShowMessageParams, TextDocumentIdentifier, Url, WorkDoneProgressParams,
    WorkspaceFolder,
    notification::{Initialized, ShowMessage},
    request::Initialize,
};
use paths::Directory;
use psp_types::{Notification, Request};
use rpc::{RpcError, core::CoreRpcHandler, plugin::VoltID, style::LineStyle};
use wasi_experimental_http_wasmtime::{HttpCtx, HttpState};
use wasmtime_wasi::{
    FsPerms, I32Exit, WasiCtxBuilder, p0,
    p1::{self, WasiP1Ctx},
};

use self::pipe::WasiPipe;
use crate::{
    News, PluginsRpc,
    volt::{VoltInfo, VoltMetadata},
};
use lsp::{
    DocumentChange, ServersRpc, client_capabilities,
    host::PluginHostHandler,
    psp::{
        PluginHandlerNotification, PluginServerHandler, PluginServerRpc,
        PluginServerRpcHandler, ResponseSender, RpcCallback,
        handle_plugin_server_message, one_line, without_message,
    },
};

pub struct Plugin {
    host: PluginHostHandler,
    configurations: Option<HashMap<String, serde_json::Value>>,
}

impl PluginServerHandler for Plugin {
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
            SpawnedPluginLoaded,
        };
        match notification {
            Initialize => {
                self.initialize();
            }
            InitializeResult(result) => {
                self.host.server_capabilities = result.capabilities;
            }
            // It ends with its loop.
            Shutdown => {}
            SpawnedPluginLoaded { plugin_id } => {
                self.host.handle_spawned_plugin_loaded(plugin_id);
            }
            SpawnedPluginFailed { plugin_id, why } => {
                self.host.handle_spawned_plugin_failed(plugin_id, &why);
            }
        }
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

    fn handle_host_request(
        &mut self,
        id: Id,
        method: String,
        params: Params,
        resp: ResponseSender,
    ) {
        self.host.handle_request(id, &method, params, &resp);
    }

    fn handle_did_save_text_document(
        &self,
        language_id: String,
        path: PathBuf,
        text_document: TextDocumentIdentifier,
        text: Rope,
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
        tokens: lsp_types::SemanticTokens,
        text: Rope,
        f: Box<dyn RpcCallback<Vec<LineStyle>, RpcError>>,
    ) {
        self.host.format_semantic_tokens(&tokens, &text, f);
    }
}

impl Plugin {
    fn initialize(&mut self) {
        let workspace = self.host.workspace.clone();
        let configurations = self.configurations.as_ref().map(unflatten_map);
        let root_uri = workspace.and_then(|p| lsp::workspace_uri(&p));
        let server_rpc = self.host.server_rpc.clone();
        let catalog_rpc = self.host.catalog_rpc.clone();
        self.host.server_rpc.server_request_async(
            Initialize::METHOD,
            #[expect(deprecated, reason = "the struct of the protocol has the old fields and has to be filled whole")]
            InitializeParams {
                process_id: Some(process::id()),
                root_path: None,
                root_uri: root_uri.clone(),
                capabilities: client_capabilities(),
                trace: None,
                client_info: None,
                locale: None,
                initialization_options: configurations,
                workspace_folders: root_uri.map(|uri| {
                    vec![WorkspaceFolder {
                        name: uri.as_str().to_string(),
                        uri,
                    }]
                }),
                work_done_progress_params: WorkDoneProgressParams::default(),
            },
            None,
            None,
            false,
            move |value| match value {
                Ok(value) => match serde_json::from_value(value) {
                    Ok(result) => {
                        server_rpc.handle_rpc(PluginServerRpc::Handler(
                            PluginHandlerNotification::InitializeResult(result),
                        ));
                        server_rpc.server_notification(
                            Initialized::METHOD,
                            InitializedParams {},
                            None,
                            None,
                            false,
                        );
                        // Before the word of it, so that the catalog misses it at no time.
                        server_rpc.set_initialized();
                        catalog_rpc.plugin_initialized(server_rpc.plugin_id);
                    }
                    Err(err) => {
                        tracing::warn!(
                            "the answer of the plugin {} to initialize is not \
                             understood, it is not told that it is initialized: \
                             {err:#}",
                            server_rpc.volt_id
                        );
                    }
                },
                Err(err) => {
                    lsp::psp::log_request_error(&err);
                }
            },
        );
    }
}

pub(crate) fn load_all_volts(
    plugin_rpc: &PluginsRpc,
    extra_plugin_paths: &[PathBuf],
    disabled_volts: &[VoltID],
) {
    let all_volts = find_all_volts(extra_plugin_paths);
    let volts = all_volts
        .into_iter()
        .filter_map(|meta| {
            meta.wasm.as_ref()?;
            let icon = volt_icon(&meta);
            plugin_rpc.news.send(&News::Installed(meta.clone(), icon));
            if disabled_volts.contains(&meta.id()) {
                return None;
            }
            Some(meta)
        })
        .collect();
    // The catalog has ended, which is all that can go wrong here.
    if let Err(err) = plugin_rpc.unactivated_volts(volts) {
        tracing::debug!(
            "the folder was closed before its plugins were found: {err}"
        );
    }
}

/// Find all installed volts.\
/// `plugin_dev_path` allows launching Lapce with a plugin on your local system for testing
/// purposes.\
/// As well, this function skips any volt in the typical plugin directory that match the name
/// of the dev plugin so as to support developing a plugin you actively use.
pub fn find_all_volts(extra_plugin_paths: &[PathBuf]) -> Vec<VoltMetadata> {
    let plugin_dir = match Directory::plugins_directory() {
        Ok(dir) => Some(dir),
        Err(err) => {
            tracing::error!("no plugin is loaded: {err}");
            None
        }
    };
    find_volts(plugin_dir, extra_plugin_paths)
}

fn find_volts(
    plugin_dir: Option<PathBuf>,
    extra_plugin_paths: &[PathBuf],
) -> Vec<VoltMetadata> {
    let Some(plugin_dir) = plugin_dir else {
        return Vec::new();
    };

    let entries = match plugin_dir.read_dir() {
        Ok(entries) => Some(entries),
        // Lapce makes the directory when the first plugin is installed.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            tracing::debug!("there is no plugin directory {plugin_dir:?}: {err}");
            None
        }
        Err(err) => {
            tracing::warn!(
                "the plugin directory {plugin_dir:?} could not be read, its \
                 plugins are not loaded: {err:#}"
            );
            None
        }
    };
    let mut plugins: Vec<VoltMetadata> = entries
        .into_iter()
        .flatten()
        .filter_map(|result| {
            let entry = match result {
                Ok(entry) => entry,
                Err(err) => {
                    tracing::warn!(
                        "an entry of the plugin directory {plugin_dir:?} could \
                         not be read and is skipped: {err:#}"
                    );
                    return None;
                }
            };
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(err) => {
                    tracing::warn!(
                        "{:?} in the plugin directory could not be examined and \
                         is skipped: {err:#}",
                        entry.path()
                    );
                    return None;
                }
            };

            // Ignore any loose files or '.' prefixed hidden directories
            if metadata.is_file() || entry.file_name().to_str()?.starts_with('.') {
                return None;
            }

            Some(entry.path())
        })
        .filter_map(|path| match load_volt(&path) {
            Ok(metadata) => Some(metadata),
            Err(e) => {
                tracing::error!("Failed to load plugin {:?}: {:?}", path, e);
                None
            }
        })
        .collect();

    for plugin_path in extra_plugin_paths {
        let mut metadata = match load_volt(plugin_path) {
            Ok(metadata) => metadata,
            Err(e) => {
                tracing::error!(
                    "Failed to load extra plugin {:?}: {:?}",
                    plugin_path,
                    e
                );
                continue;
            }
        };

        let pos = plugins.iter().position(|meta| {
            meta.name == metadata.name && meta.author == metadata.author
        });

        if let Some(pos) = pos {
            std::mem::swap(&mut plugins[pos], &mut metadata);
        } else {
            plugins.push(metadata);
        }
    }

    plugins
}

/// Returns an instance of "`VoltMetadata`" or an error if there is no file in the path,
/// the contents of the file cannot be read into a string, or the content read cannot
/// be converted to an instance of "`VoltMetadata`".
///
/// # Errors
///
/// Fails when there is no `volt.toml` in the folder, or it is not one of a plugin.
///
/// # Examples
///
/// ```
/// use fs::File;
/// use std::io::Write;
/// use plugin::{volt::VoltMetadata, wasi::load_volt};
///
/// let parent_path = std::env::current_dir().unwrap();
/// let mut file = File::create(parent_path.join("volt.toml")).unwrap();
/// let _ = writeln!(file, "name = \"plugin\" \n version = \"0.1\"");
/// let _ = writeln!(file, "display-name = \"Plugin\" \n author = \"Author\"");
/// let _ = writeln!(file, "description = \"Useful plugin\"");///
/// let volt_metadata = match load_volt(&parent_path) {
///     Ok(volt_metadata) => volt_metadata,
///     Err(error) => panic!("{}", error),
/// };
/// assert_eq!(
///     volt_metadata,
///     VoltMetadata {
///         name: "plugin".to_string(),
///         version: "0.1".to_string(),
///         display_name: "Plugin".to_string(),
///         author: "Author".to_string(),
///         description: "Useful plugin".to_string(),
///         icon: None,
///         repository: None,
///         wasm: None,
///         color_themes: None,
///         icon_themes: None,
///         dir: parent_path.canonicalize().ok(),
///         activation: None,
///         config: None
///     }
/// );
/// let _ = fs::remove_file(parent_path.join("volt.toml"));
/// ```
pub fn load_volt(path: &Path) -> Result<VoltMetadata> {
    let path = path.canonicalize()?;
    let mut file = fs::File::open(path.join("volt.toml"))?;
    let mut contents = String::new();
    file.read_to_string(&mut contents)?;
    let mut meta: VoltMetadata = toml::from_str(&contents)?;

    meta.dir = Some(path.clone());
    // One whose file is missing keeps it, to be told apart from a theme.
    meta.wasm = meta.wasm.as_ref().and_then(|wasm| {
        let wasm = path.join(wasm);
        let wasm = wasm.canonicalize().unwrap_or(wasm);
        Some(wasm.to_str()?.to_string())
    });
    // FIXME: This does `meta.color_themes = Some([])` in case, for example,
    // it cannot find matching files, but in that case it should do `meta.color_themes = None`
    meta.color_themes = meta.color_themes.as_ref().map(|themes| {
        themes
            .iter()
            .filter_map(|theme| theme_file(&path, theme))
            .collect()
    });
    // FIXME: This does `meta.icon_themes = Some([])` in case, for example,
    // it cannot find matching files, but in that case it should do `meta.icon_themes = None`
    meta.icon_themes = meta.icon_themes.as_ref().map(|themes| {
        themes
            .iter()
            .filter_map(|theme| theme_file(&path, theme))
            .collect()
    });

    Ok(meta)
}

/// The full path of the theme file a plugin in `plugin` names, or `None`, which is logged,
/// for one that is not there.
fn theme_file(plugin: &Path, theme: &str) -> Option<String> {
    let file = plugin.join(theme);
    match file.canonicalize() {
        Ok(file) => {
            let path = file.to_str().map(str::to_string);
            if path.is_none() {
                tracing::warn!(
                    "the theme {file:?} is left out, its path is not Unicode"
                );
            }
            path
        }
        Err(err) => {
            tracing::warn!(
                "the theme {file:?} that its plugin names is left out: {err:#}"
            );
            None
        }
    }
}

/// Finds the plugin on the disk and hands it over to the catalog.
///
/// # Errors
///
/// Fails when the plugin is not installed or the loop of the plugins has ended.
pub(crate) fn enable_volt(
    plugin_rpc: &PluginsRpc,
    extra_plugin_paths: &[PathBuf],
    volt: &VoltInfo,
) -> Result<()> {
    let id = volt.id();
    let meta = find_all_volts(extra_plugin_paths)
        .into_iter()
        .find(|meta| meta.id() == id)
        .ok_or_else(|| anyhow!("there is no plugin {id}"))?;
    plugin_rpc.unactivated_volts(vec![meta])?;
    Ok(())
}

/// Starts `meta` and tells the person if it does not start.
pub(crate) fn start_or_tell(
    workspace: Option<PathBuf>,
    configurations: Option<HashMap<String, serde_json::Value>>,
    plugin_rpc: &ServersRpc,
    meta: &VoltMetadata,
) {
    // A theme, which has nothing to start.
    if meta.wasm.is_none() {
        return;
    }
    let (core_rpc, name) = (plugin_rpc.core_rpc.clone(), meta.display_name.clone());
    if let Err(err) = start_volt(workspace, configurations, plugin_rpc, meta) {
        tell_not_started(&core_rpc, &name, &err);
    }
}

pub(crate) fn tell_not_started(
    core_rpc: &CoreRpcHandler,
    name: &str,
    err: &anyhow::Error,
) {
    tracing::error!("{name} did not start: {err:?}");
    let message = format!(
        "{name} did not start: {}. Reload Plugin tries it again.",
        reason(err)
    );
    core_rpc.show_error(&format!("Plugin: {name}"), message);
}

/// Why `err` came about, in one line for a message. A plugin can have ended by itself too.
#[must_use]
pub fn reason(err: &anyhow::Error) -> String {
    match err.downcast_ref::<I32Exit>() {
        Some(exit) => format!("it exited with code {}", exit.0),
        None => lsp::psp::reason(err),
    }
}

/// What a panic says of itself in `stderr`, in Rust's words or Go's.
fn panic_text(stderr: &str) -> Option<String> {
    let lines: Vec<_> = stderr
        .lines()
        .skip_while(|line| {
            !line.contains(" panicked at ") && !line.starts_with("panic: ")
        })
        .take_while(|line| {
            !line.starts_with("note: ") && !line.starts_with("goroutine ")
        })
        .collect();
    (!lines.is_empty()).then(|| one_line(&lines.join(" ")))
}

/// Ends what waits for a volt, and what it has given itself, once its thread ends.
struct EndsIo {
    volt: PluginServerRpcHandler,
    catalog: ServersRpc,
}

impl Drop for EndsIo {
    fn drop(&mut self) {
        self.volt.end_io();
        self.catalog.take_back(self.volt.plugin_id);
        self.catalog.core_rpc.servers_changed();
    }
}

/// What the program of the plugin sees of the computer: its own folder and the three pipes.
fn system_of(
    meta: &VoltMetadata,
    [stdin, stdout, stderr]: [&WasiPipe; 3],
) -> Result<WasiP1Ctx> {
    let volt_path = meta
        .dir
        .as_ref()
        .ok_or_else(|| anyhow!("plugin meta doesn't have dir"))?;

    let volt_uri = Url::from_directory_path(volt_path)
        .map_err(|()| anyhow!("can't convert folder path to uri"))?;
    Ok(WasiCtxBuilder::new()
        .inherit_env()
        .env("VOLT_OS", std::env::consts::OS)
        .env("VOLT_ARCH", std::env::consts::ARCH)
        .env("VOLT_LIBC", "")
        .env("VOLT_URI", volt_uri)
        .stdin(stdin.clone())
        .stdout(stdout.clone())
        .stderr(stderr.clone())
        // The volt's thread is its own. Without this each call on a file goes to another and back.
        .allow_blocking_current_thread(true)
        .preopened_dir(volt_path, "/", FsPerms::ReadWrite)?
        .build_p1())
}

/// What answers the plugin, for the files that it says it is for.
fn host_of(
    workspace: Option<PathBuf>,
    meta: &VoltMetadata,
    plugin_rpc: &ServersRpc,
    rpc: &PluginServerRpcHandler,
) -> PluginHostHandler {
    PluginHostHandler::new(
        workspace,
        meta.dir.clone(),
        meta.id(),
        meta.display_name.clone(),
        &meta
            .activation
            .iter()
            .flat_map(|m| m.language.iter().flatten())
            .cloned()
            .map(|s| DocumentFilter {
                language: Some(s),
                pattern: None,
                scheme: None,
            })
            .chain(
                meta.activation
                    .iter()
                    .flat_map(|m| m.workspace_contains.iter().flatten())
                    .cloned()
                    .map(|s| DocumentFilter {
                        language: None,
                        pattern: Some(s),
                        scheme: None,
                    }),
            )
            .collect::<Vec<_>>(),
        plugin_rpc.core_rpc.clone(),
        rpc.clone(),
        plugin_rpc.clone(),
    )
}

/// Gives the messages to the volt one after another, until it is asked to end or stops by itself.
fn give_messages(
    messages: Receiver<JsonRpc>,
    mut give: impl FnMut(&str) -> Result<()>,
    log_stderr: &impl Fn() -> String,
    ends: &EndsIo,
    name: &str,
) {
    let volt_id = &ends.volt.volt_id;
    for msg in messages {
        if msg.get_method() == Some(lsp_types::request::Shutdown::METHOD) {
            return;
        }
        let message = match serde_json::to_string(&msg) {
            Ok(message) => message,
            // Lapce built the message itself, so this is a bug of Lapce.
            Err(err) => {
                tracing::error!(
                    "a message for the plugin {volt_id} could not be serialized \
                     and is dropped: {err:#}"
                );
                continue;
            }
        };
        // After an exit or a panic its memory is in no state to go on with.
        if let Err(err) = give(&message) {
            tracing::error!("the plugin {volt_id} has stopped: {err:?}");
            let why = panic_text(&log_stderr()).unwrap_or_else(|| reason(&err));
            let message = ShowMessageParams {
                typ: MessageType::ERROR,
                message: format!(
                    "{name} has stopped: {why}. Reload Plugin starts it again."
                ),
            };
            // After what it has still sent itself.
            ends.volt.handle_rpc(PluginServerRpc::HostNotification {
                method: ShowMessage::METHOD.to_string(),
                params: Params::from(
                    serde_json::to_value(message).expect("a message is plain data"),
                ),
                from: String::new(),
            });
            return;
        }
        // So that what it writes later is told from this.
        log_stderr();
    }
}

/// Handles the message that the volt has just written, and gives it the answer if it wants one.
fn answer_volt(
    rpc: &PluginServerRpcHandler,
    message: Vec<u8>,
    stdin: &WasiPipe,
    volt_name: &str,
) {
    match String::from_utf8(message) {
        Ok(msg) => {
            if let Some(resp) = handle_plugin_server_message(rpc, &msg, volt_name) {
                match serde_json::to_string(&resp) {
                    Ok(msg) => {
                        stdin.write(format!("{msg}\n").as_bytes());
                    }
                    // Lapce built the answer itself, so this is a bug of Lapce.
                    Err(err) => tracing::error!(
                        "an answer to {volt_name} could not be serialized \
                         and is dropped: {err:#}"
                    ),
                }
            }
        }
        Err(err) => {
            tracing::warn!(
                "a message of {volt_name} is not UTF-8 and is dropped: {err:#}"
            );
        }
    }
}

/// Says to who waits for the start whether the volt can be called.
fn tell_start<T>(
    started: wasmtime::Result<T>,
    waits: &Sender<wasmtime::Result<()>>,
    volt_id: &VoltID,
) -> Option<T> {
    match started {
        Ok(handle_rpc) => {
            // `start_volt` waits for this answer before it returns, so the
            // receiver is there.
            if waits.send(Ok(())).is_err() {
                tracing::error!(
                    "nobody waits for the start of the plugin {volt_id}"
                );
            }
            Some(handle_rpc)
        }
        Err(err) => {
            if let Err(unsent) = waits.send(Err(err))
                && let Err(err) = unsent.0
            {
                tracing::error!(
                    "the plugin {volt_id} does not start, and nobody \
                         waits to be told: {err:?}"
                );
            }
            None
        }
    }
}

/// Starts the program of the plugin.
///
/// # Errors
///
/// Fails when the plugin has no program, or it is not one that can run here.
pub(crate) fn start_volt(
    workspace: Option<PathBuf>,
    configurations: Option<HashMap<String, serde_json::Value>>,
    plugin_rpc: &ServersRpc,
    meta: &VoltMetadata,
) -> Result<()> {
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::from_file(
        &engine,
        meta.wasm
            .as_ref()
            .ok_or_else(|| anyhow!("no wasm in plugin"))?,
    )?;
    let mut linker = wasmtime::Linker::new(&engine);
    p1::add_to_linker_sync(&mut linker, |s| s)?;
    p0::add_to_linker_sync(&mut linker, |s| s)?;
    HttpState::new()?.add_to_linker(&mut linker, |_| HttpCtx {
        allowed_hosts: Some(vec!["insecure:allow-all".to_string()]),
        max_concurrent_requests: Some(100),
    })?;

    let (stdin, stdout, stderr) = (
        WasiPipe::default(),
        WasiPipe::default(),
        WasiPipe::default(),
    );
    let wasi = system_of(meta, [&stdin, &stdout, &stderr])?;
    let mut store = wasmtime::Store::new(&engine, wasi);
    // What a volt can hand over in one call, such as a file it writes at once, has no limit.
    store.set_hostcall_fuel(usize::MAX);

    let (io_tx, io_rx) = crossbeam_channel::unbounded();
    let rpc = PluginServerRpcHandler::new(meta.id(), None, None, io_tx);

    let local_rpc = rpc.clone();
    let local_stdin = stdin.clone();
    let volt_name = format!("volt {}", meta.name);
    linker.func_wrap("lapce", "host_handle_rpc", move || {
        answer_volt(&local_rpc, stdout.read_all(), &local_stdin, &volt_name);
    })?;
    let log_target = format!("plugin::wasi::{}::{}", meta.author, meta.name);
    let log_stderr = move || {
        let msg = String::from_utf8_lossy(&stderr.read_all()).into_owned();
        if !msg.is_empty() {
            let said = without_message(&msg);
            tracing_log::log::log!(target: &log_target, tracing_log::log::Level::Debug, "{said}");
        }
        msg
    };
    let to_log = log_stderr.clone();
    linker.func_wrap("lapce", "host_handle_stderr", move || {
        to_log();
    })?;
    linker.module(&mut store, "", &module)?;
    let (local_rpc, catalog) = (rpc.clone(), plugin_rpc.clone());
    let (fits_tx, fits_rx) = mpsc::channel();
    let volt_id = meta.id();
    let name = meta.display_name.clone();
    thread::spawn(move || {
        // Also when a function of the host panics, which goes on through the volt.
        let ends = EndsIo {
            volt: local_rpc,
            catalog,
        };
        let handle_rpc =
            linker
                .instantiate(&mut store, &module)
                .and_then(|instance| {
                    instance.get_typed_func::<(), ()>(&mut store, "handle_rpc")
                });
        let Some(handle_rpc) = tell_start(handle_rpc, &fits_tx, &volt_id) else {
            return;
        };
        let give = |message: &str| {
            stdin.write(format!("{message}\n").as_bytes());
            handle_rpc.call(&mut store, ()).map_err(anyhow::Error::from)
        };
        give_messages(io_rx, give, &log_stderr, &ends, &name);
    });

    let mut plugin = Plugin {
        host: host_of(workspace, meta, plugin_rpc, &rpc),
        configurations,
    };
    let local_rpc = rpc.clone();
    thread::spawn(move || {
        local_rpc.mainloop(&mut plugin);
    });

    // Asked only now, since the wasm's start can wait for the main loop's answer.
    if let Err(err) = fits_rx.recv().unwrap_or_else(|err| Err(err.into())) {
        rpc.shutdown();
        return Err(anyhow::Error::from(err)
            .context(format!("the plugin {} does not start", meta.id())));
    }

    if let Err(err) = plugin_rpc.plugin_server_loaded(rpc.clone()) {
        // The catalog has ended, as it does when Lapce closes: the plugin has no one
        // to serve.
        tracing::debug!(
            "the plugin {} is ended, the plugin catalog is gone: {err:#}",
            meta.id()
        );
        rpc.shutdown();
    }
    Ok(())
}

fn unflatten_map(map: &HashMap<String, serde_json::Value>) -> serde_json::Value {
    let mut new = serde_json::json!({});
    for (key, value) in map {
        let mut current = new.as_object_mut().expect("it is made as an object");
        let parts: Vec<&str> = key.split('.').collect();
        let total_parts = parts.len();
        for (i, part) in parts.into_iter().enumerate() {
            if i + 1 < total_parts {
                if !current.get(part).is_some_and(serde_json::Value::is_object) {
                    current.insert(part.to_string(), serde_json::json!({}));
                }
                current = current
                    .get_mut(part)
                    .and_then(|it| it.as_object_mut())
                    .expect("an object was put there above");
            } else {
                current.insert(part.to_string(), value.clone());
            }
        }
    }
    new
}

pub(crate) fn volt_icon(volt: &VoltMetadata) -> Option<Vec<u8>> {
    let dir = volt.dir.as_ref()?;
    let icon = dir.join(volt.icon.as_ref()?);
    match fs::read(&icon) {
        Ok(icon) => Some(icon),
        Err(err) => {
            tracing::warn!(
                "the icon {icon:?} of the plugin {} could not be read: {err:#}",
                volt.id()
            );
            None
        }
    }
}
