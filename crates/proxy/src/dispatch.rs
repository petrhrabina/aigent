use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::{Result, anyhow};
use buffer::{Buffer, CannotOpen, OutOfStep, Saved, disk, get_mod_time};
use crossbeam_channel::Sender;
use encoding::rope_text_pos::RopeTextPosition;
use floem_editor_core::buffer::rope_text::RopeTextRef;
use floem_rope::{RopeDelta, find::is_multiline_regex};
use grep_matcher::{LineTerminator, Matcher};
use grep_regex::RegexMatcherBuilder;
use grep_searcher::{SearcherBuilder, sinks::UTF8};
use indexmap::IndexMap;
use lsp_types::{
    MessageType, Position, Range, ShowMessageParams, TextDocumentItem, Url,
};
use parking_lot::Mutex;
use plugin_host::{PluginCatalogRpcHandler, catalog::PluginCatalog};
use pty::{Msg, Terminal, TerminalSender, WindowSize};
use rpc::{
    RequestId, RpcError,
    buffer::BufferId,
    core::{CoreNotification, CoreRpcHandler, FileChanged},
    disk::{DiskStamp, Overwrite},
    file::{FileNodeItem, path_after_rename},
    file_line::FileLine,
    proxy::{
        ProxyHandler, ProxyNotification, ProxyRequest, ProxyResponse,
        ProxyRpcHandler, SearchMatch,
    },
    source_control::{DiffInfo, FileDiff},
    style::{LineStyle, SemanticStyles},
    terminal::TermId,
};

use crate::{
    git::{
        WorkspaceRepository, file_get_head, git_checkout, git_diff_new, git_folders,
        git_folders_outside, git_get_remote_file_url, git_init, git_or_log,
        has_no_head, plain,
    },
    git_patch::{self, line_changes, patch},
    git_write::{self, Refused},
    quiet_paths::when_quiet,
    watcher::{FileWatcher, Notify, WatchToken},
};

const OPEN_FILE_EVENT_TOKEN: WatchToken = WatchToken(1);
const WORKSPACE_EVENT_TOKEN: WatchToken = WatchToken(2);
const GIT_EVENT_TOKEN: WatchToken = WatchToken(3);

type GitChange = Box<dyn FnOnce() + Send>;

pub struct Dispatcher {
    workspace: Option<PathBuf>,
    pub proxy_rpc: ProxyRpcHandler,
    core_rpc: CoreRpcHandler,
    catalog_rpc: PluginCatalogRpcHandler,
    buffers: HashMap<PathBuf, Buffer>,
    /// For an open file outside the workspace that is gone, the folder that is watched for it.
    awaited_in: HashMap<PathBuf, PathBuf>,
    /// The new paths of renamed open files by their old ones. The app goes on with an old one until
    /// it has the answer to the rename.
    renamed: HashMap<PathBuf, PathBuf>,
    terminals: HashMap<TermId, TerminalSender>,
    file_watcher: FileWatcher,
    /// The state of git that the app was told last.
    last_diff: Arc<Mutex<DiffInfo>>,
    /// The way to the thread that changes the repository, once there was something for it.
    git_changes: Option<Sender<GitChange>>,
    window_id: usize,
    tab_id: usize,
}

impl ProxyHandler for Dispatcher {
    fn handle_notification(&mut self, rpc: ProxyNotification) {
        use ProxyNotification::*;
        match rpc {
            Initialize {
                workspace,
                disabled_volts,
                extra_plugin_paths,
                plugin_configurations,
                window_id,
                tab_id,
            } => {
                self.window_id = window_id;
                self.tab_id = tab_id;
                self.workspace = workspace;
                self.file_watcher.notify(FileWatchNotifier::new(
                    self.workspace.clone(),
                    self.core_rpc.clone(),
                    self.proxy_rpc.clone(),
                    self.last_diff.clone(),
                ));
                self.report_git_changes();
                if let Some(workspace) = self.workspace.as_ref() {
                    watch_workspace(&mut self.file_watcher, workspace);
                }

                let plugin_rpc = self.catalog_rpc.clone();
                let workspace = self.workspace.clone();
                thread::spawn(move || {
                    let mut plugin = PluginCatalog::new(
                        workspace,
                        disabled_volts,
                        extra_plugin_paths,
                        plugin_configurations,
                        plugin_rpc.clone(),
                    );
                    plugin_rpc.mainloop(&mut plugin);
                });
            }
            OpenPaths { paths } => {
                self.core_rpc
                    .notification(CoreNotification::OpenPaths { paths });
            }
            OpenFileChanged { path } => {
                // It can be a folder, that came or went with what is in it.
                let open: Vec<_> = self
                    .buffers
                    .keys()
                    .filter(|open| open.starts_with(&path))
                    .cloned()
                    .collect();
                for path in open {
                    self.open_file_reported(path);
                }
            }
            Shutdown {} => {
                self.catalog_rpc.shutdown();
                for sender in self.terminals.values() {
                    sender.send(Msg::Shutdown);
                }
                self.proxy_rpc.shutdown();
            }
            TookDiskText { path } => {
                let path = self.current_path(path);
                if let Some(buffer) = self.buffers.get(&path) {
                    self.catalog_rpc
                        .did_save_text_document(&path, buffer.rope.clone());
                }
            }
            TextComesFrom { path, on_disk } => {
                let path = self.current_path(path);
                if let Some(buffer) = self.buffers.get_mut(&path) {
                    buffer.text_from = on_disk;
                }
            }
            Update {
                buffer_id,
                path,
                deltas,
                rev,
            } => {
                let Some(buffer) = self.open_buffer_of(buffer_id, &path) else {
                    tracing::error!("A change of {path:?}, which is not open");
                    return;
                };
                let old_text = buffer.rope.clone();
                // What does not follow the text here must not reach the servers either.
                if buffer.update(&deltas, rev).is_err() {
                    if buffer.falls_out_of_step() {
                        tracing::warn!(
                            "change {rev} of {path:?} does not follow change {}, \
                             the whole text is asked for",
                            buffer.rev
                        );
                        let path = buffer.path.clone();
                        self.core_rpc.text_needed(path);
                    }
                    return;
                }
                let (path, text) = (buffer.path.clone(), buffer.rope.clone());
                self.catalog_rpc
                    .did_change_text_document(&path, rev, deltas, old_text, text);
            }
            SetText {
                buffer_id,
                path,
                text,
                rev,
            } => {
                let Some(buffer) = self.open_buffer_of(buffer_id, &path) else {
                    tracing::error!("A change of {path:?}, which is not open");
                    return;
                };
                let old_text = buffer.rope.clone();
                buffer.set_text(&text, rev);
                let (path, text) = (buffer.path.clone(), buffer.rope.clone());
                let whole = RopeDelta::simple_edit(.., text.clone(), old_text.len());
                self.catalog_rpc.did_change_text_document(
                    &path,
                    rev,
                    vec![whole],
                    old_text,
                    text,
                );
            }
            CloseBuffer { buffer_id, path } => {
                if let Some(buffer) = self.open_buffer_of(buffer_id, &path) {
                    let path = buffer.path.clone();
                    self.close_buffer(&path);
                }
            }
            UpdatePluginConfigs { configs } => {
                if let Err(err) = self.catalog_rpc.update_plugin_configs(configs) {
                    tracing::error!("{:?}", err);
                }
            }
            NewTerminal { term_id, profile } => {
                let mut terminal = match Terminal::new(term_id, profile, 50, 10) {
                    Ok(terminal) => terminal,
                    Err(e) => {
                        self.core_rpc.terminal_launch_failed(term_id, e.to_string());
                        return;
                    }
                };

                let child_id = Some(terminal.pty.child().id());

                self.core_rpc.terminal_process_id(term_id, child_id);
                let tx = terminal.tx.clone();
                let poller = terminal.poller.clone();
                let sender = TerminalSender::new(tx, poller);
                self.terminals.insert(term_id, sender);
                let rpc = self.core_rpc.clone();
                thread::spawn(move || {
                    terminal.run(rpc);
                });
            }
            TerminalWrite { term_id, content } => {
                if let Some(tx) = self.terminals.get(&term_id) {
                    tx.send(Msg::Input(content.into_bytes().into()));
                }
            }
            TerminalResize {
                term_id,
                width,
                height,
            } => {
                if let Some(tx) = self.terminals.get(&term_id) {
                    let size = WindowSize {
                        num_lines: height as u16,
                        num_cols: width as u16,
                        cell_width: 1,
                        cell_height: 1,
                    };

                    tx.send(Msg::Resize(size));
                }
            }
            TerminalClose { term_id } => {
                if let Some(tx) = self.terminals.remove(&term_id) {
                    tx.send(Msg::Shutdown);
                }
            }
            DapStart {
                config,
                breakpoints,
            } => {
                if let Err(err) = self.catalog_rpc.dap_start(config, breakpoints) {
                    tracing::error!("{:?}", err);
                }
            }
            DapProcessId {
                dap_id,
                process_id,
                term_id,
            } => {
                if let Err(err) =
                    self.catalog_rpc.dap_process_id(dap_id, process_id, term_id)
                {
                    tracing::error!("{:?}", err);
                }
            }
            DapContinue { dap_id, thread_id } => {
                if let Err(err) = self.catalog_rpc.dap_continue(dap_id, thread_id) {
                    tracing::error!("{:?}", err);
                }
            }
            DapPause { dap_id, thread_id } => {
                if let Err(err) = self.catalog_rpc.dap_pause(dap_id, thread_id) {
                    tracing::error!("{:?}", err);
                }
            }
            DapStepOver { dap_id, thread_id } => {
                if let Err(err) = self.catalog_rpc.dap_step_over(dap_id, thread_id) {
                    tracing::error!("{:?}", err);
                }
            }
            DapStepInto { dap_id, thread_id } => {
                if let Err(err) = self.catalog_rpc.dap_step_into(dap_id, thread_id) {
                    tracing::error!("{:?}", err);
                }
            }
            DapStepOut { dap_id, thread_id } => {
                if let Err(err) = self.catalog_rpc.dap_step_out(dap_id, thread_id) {
                    tracing::error!("{:?}", err);
                }
            }
            DapStop { dap_id } => {
                if let Err(err) = self.catalog_rpc.dap_stop(dap_id) {
                    tracing::error!("{:?}", err);
                }
            }
            DapDisconnect { dap_id } => {
                if let Err(err) = self.catalog_rpc.dap_disconnect(dap_id) {
                    tracing::error!("{:?}", err);
                }
            }
            DapRestart {
                dap_id,
                breakpoints,
            } => {
                if let Err(err) = self.catalog_rpc.dap_restart(dap_id, breakpoints) {
                    tracing::error!("{:?}", err);
                }
            }
            DapSetBreakpoints {
                dap_id,
                path,
                breakpoints,
            } => {
                if let Err(err) =
                    self.catalog_rpc
                        .dap_set_breakpoints(dap_id, path, breakpoints)
                {
                    tracing::error!("{:?}", err);
                }
            }
            InstallVolt { volt } => {
                let catalog_rpc = self.catalog_rpc.clone();
                if let Err(err) = catalog_rpc.install_volt(volt) {
                    tracing::error!("{:?}", err);
                }
            }
            ReloadVolt { volt } => {
                if let Err(err) = self.catalog_rpc.reload_volt(volt) {
                    tracing::error!("{:?}", err);
                }
            }
            RemoveVolt { volt } => {
                if let Err(err) = self.catalog_rpc.remove_volt(volt) {
                    tracing::error!("{:?}", err);
                }
            }
            DisableVolt { volt } => {
                if let Err(err) = self.catalog_rpc.stop_volt(volt) {
                    tracing::error!("{:?}", err);
                }
            }
            EnableVolt { volt } => {
                if let Err(err) = self.catalog_rpc.enable_volt(volt) {
                    tracing::error!("{:?}", err);
                }
            }
            GitCheckout { reference } => {
                if let Some(workspace) = self.workspace.as_ref() {
                    match git_checkout(workspace, &reference) {
                        Ok(()) => self.report_git_changes(),
                        Err(e) => self.show_git_error("Git Checkout failure", &e),
                    }
                }
            }
            GitInit {} => {
                if let Some(workspace) = self.workspace.as_ref() {
                    match git_init(workspace) {
                        Ok(()) => (),
                        Err(e) => self.show_git_error("Git Init failure", &e),
                    }
                }
            }
            LspCancel { id } => self.catalog_rpc.cancel(id),
            EditApplied { id, failure } => {
                self.catalog_rpc.edit_applied(id, failure);
            }
        }
    }

    fn handle_request(&mut self, id: RequestId, rpc: ProxyRequest) {
        use ProxyRequest::*;
        match rpc {
            NewBuffer { buffer_id, path } => {
                let result = match Buffer::open(buffer_id, path) {
                    Ok(buffer) => {
                        let answer = ProxyResponse::NewBufferResponse {
                            content: buffer.get_document(),
                            rev: buffer.rev,
                            on_disk: buffer.path.exists(),
                            text_from: Some(buffer.text_from.clone()),
                        };
                        self.open_buffer(buffer);
                        Ok(answer)
                    }
                    Err(err) => Err(RpcError {
                        code: match err {
                            CannotOpen::NotText(_) => RpcError::NOT_TEXT,
                            CannotOpen::Unreadable(_) => 0,
                        },
                        message: err.to_string(),
                    }),
                };
                self.respond_rpc(id, result);
            }
            ReopenBuffer {
                buffer_id,
                path,
                content,
                rev,
                on_disk,
            } => {
                let buffer =
                    Buffer::reopened(buffer_id, path, &content, rev, on_disk);
                self.open_buffer(buffer);
                self.respond_rpc(id, Ok(ProxyResponse::Success {}));
            }
            BufferHead { path } => {
                let result = if let Some(workspace) = self.workspace.as_ref() {
                    match file_get_head(workspace, &path) {
                        Ok((_blob_id, content)) => {
                            Ok(ProxyResponse::BufferHeadResponse {
                                version: "head".to_string(),
                                content,
                            })
                        }
                        Err(err) => {
                            // No one who asks tells of it.
                            if has_no_head(&err) {
                                tracing::debug!("{}: {err}", path.display());
                            } else {
                                tracing::error!("{}: {err}", path.display());
                            }
                            Err(RpcError {
                                code: 0,
                                message: format!("can't get file head: {err}"),
                            })
                        }
                    }
                } else {
                    tracing::error!("{}: no workspace set", path.display());
                    Err(RpcError {
                        code: 0,
                        message: "no workspace set".to_string(),
                    })
                };
                self.respond_rpc(id, result);
            }
            GlobalSearch {
                pattern,
                case_sensitive,
                whole_word,
                is_regex,
            } => {
                static WORKER_ID: AtomicU64 = AtomicU64::new(0);
                let our_id = WORKER_ID.fetch_add(1, Ordering::SeqCst) + 1;

                let workspace = self.workspace.clone();
                let buffers = self
                    .buffers
                    .iter()
                    .map(|p| p.0)
                    .cloned()
                    .collect::<Vec<PathBuf>>();
                let proxy_rpc = self.proxy_rpc.clone();

                // Perform the search on another thread to avoid blocking the proxy thread
                thread::spawn(move || {
                    proxy_rpc.handle_response(
                        id,
                        search_in_path(
                            our_id,
                            &WORKER_ID,
                            workspace
                                .iter()
                                .flat_map(|w| {
                                    ignore::Walk::new(w).filter_map(walked)
                                })
                                .chain(buffers.iter().flat_map(|p| {
                                    ignore::Walk::new(p).filter_map(walked)
                                }))
                                .map(|p| p.into_path()),
                            &pattern,
                            case_sensitive,
                            whole_word,
                            is_regex,
                        ),
                    );
                });
            }
            CompletionResolve {
                plugin_id,
                completion_item,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.for_request(id).completion_resolve(
                    plugin_id,
                    *completion_item,
                    move |result| {
                        let result = result.map(|item| {
                            ProxyResponse::CompletionResolveResponse {
                                item: Box::new(item),
                            }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetHover {
                request_id,
                path,
                position,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.for_request(id).hover(
                    &path,
                    position,
                    move |_, result| {
                        let result = result.map(|hover| {
                            ProxyResponse::HoverResponse { request_id, hover }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetCompletions {
                path,
                position,
                typed,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.for_request(id).completion(
                    &path,
                    position,
                    typed,
                    move |plugin_id, result| {
                        let result = result.map(|resp| {
                            ProxyResponse::GetCompletionsResponse { plugin_id, resp }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetSignature {
                path,
                position,
                typed,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.for_request(id).signature_help(
                    &path,
                    position,
                    typed,
                    move |_, result| {
                        let result = result.map(|help| {
                            ProxyResponse::GetSignatureResponse { help }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetAbilities { path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.abilities(&path, move |result| {
                    let result = result.map(|abilities| {
                        ProxyResponse::GetAbilitiesResponse { abilities }
                    });
                    proxy_rpc.handle_response(id, result);
                });
            }
            ExecuteCommand { plugin_id, command } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.for_request(id).execute_command(
                    plugin_id,
                    command,
                    move |result| {
                        // What a command returns is for who knows what it does.
                        let result = result.map(|_| ProxyResponse::Success {});
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetReferences { path, position } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_references(
                    &path,
                    position,
                    move |_, result| {
                        let result = result.map(|references| {
                            ProxyResponse::GetReferencesResponse { references }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GitPatch { path } => {
                let path = path.map(|path| plain(&path));
                let open = self.open_texts();
                self.ask_git(id, move |workspace, known| {
                    let patch = patch(workspace, known, path.as_deref(), &open)?;
                    Ok(ProxyResponse::GitPatchResponse { patch })
                });
            }
            GitLineChanges { path } => {
                let path = self.current_path(path);
                let Some(buffer) = self.buffers.get(&path) else {
                    return self.respond_rpc(id, Err(not_open(&path)));
                };
                let (path, text) = (plain(&path), buffer.rope.clone());
                self.ask_git(id, move |workspace, known| {
                    let changes = line_changes(workspace, known, &path, text)?;
                    Ok(ProxyResponse::GitLineChangesResponse { changes })
                });
            }
            GitStage { paths, is_staged } => {
                let paths: Vec<_> = paths.iter().map(|it| plain(it)).collect();
                self.change_git(id, move |workspace| {
                    git_write::stage(workspace, &paths, is_staged)
                });
            }
            GitCommit { message } => {
                self.change_git(id, move |workspace| {
                    git_write::commit(workspace, &message)
                });
            }
            GitThrowAway { paths } => {
                let paths: Vec<_> = paths.iter().map(|it| plain(it)).collect();
                self.change_git(id, move |workspace| {
                    git_write::throw_away(workspace, &paths)
                });
            }
            GitGetRemoteFileUrl { file } => {
                if let Some(workspace) = self.workspace.as_ref() {
                    match git_get_remote_file_url(workspace, &file) {
                        Ok(s) => self.proxy_rpc.handle_response(
                            id,
                            Ok(ProxyResponse::GitGetRemoteFileUrl { file_url: s }),
                        ),
                        Err(e) => {
                            self.show_git_error("Git Remote failure", &e);
                            self.respond_rpc(
                                id,
                                Err(RpcError {
                                    code: 0,
                                    message: e.to_string(),
                                }),
                            );
                        }
                    }
                }
            }
            GetDefinition {
                request_id,
                path,
                position,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.for_request(id).get_definition(
                    &path,
                    position,
                    move |_, result| {
                        let result = result.map(|definition| {
                            ProxyResponse::GetDefinitionResponse {
                                request_id,
                                definition,
                            }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetTypeDefinition {
                request_id,
                path,
                position,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_type_definition(
                    &path,
                    position,
                    move |_, result| {
                        let result = result.map(|definition| {
                            ProxyResponse::GetTypeDefinition {
                                request_id,
                                definition,
                            }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            ShowCallHierarchy { path, position } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.show_call_hierarchy(
                    &path,
                    position,
                    move |_, result| {
                        let result = result.map(|items| {
                            ProxyResponse::ShowCallHierarchyResponse { items }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            CallHierarchyIncoming {
                path,
                call_hierarchy_item,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.call_hierarchy_incoming(
                    &path,
                    call_hierarchy_item,
                    move |_, result| {
                        let result = result.map(|items| {
                            ProxyResponse::CallHierarchyIncomingResponse { items }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetInlayHints { path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                let Some(buffer) = self.buffers.get(&path) else {
                    return self.respond_rpc(id, Err(not_open(&path)));
                };
                let range = Range {
                    start: Position::new(0, 0),
                    end: RopeTextRef::new(&buffer.rope)
                        .offset_to_position(buffer.rope.len()),
                };
                self.catalog_rpc.for_request(id).get_inlay_hints(
                    &path,
                    range,
                    move |_, result| {
                        let result = result
                            .map(|hints| ProxyResponse::GetInlayHints { hints });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetInlineCompletions {
                path,
                position,
                trigger_kind,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_inline_completions(
                    &path,
                    position,
                    trigger_kind,
                    move |_, result| {
                        let result = result.map(|completions| {
                            ProxyResponse::GetInlineCompletions { completions }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetSemanticTokens { path } => {
                let Some(buffer) = self.buffers.get(&path) else {
                    return self.respond_rpc(id, Err(not_open(&path)));
                };
                let text = buffer.rope.clone();
                let rev = buffer.rev;
                let len = buffer.rope.len();
                let local_path = path.clone();
                let proxy_rpc = self.proxy_rpc.clone();
                let catalog_rpc = self.catalog_rpc.clone();

                let handle_tokens =
                    move |result: Result<Vec<LineStyle>, RpcError>| match result {
                        Ok(styles) => {
                            proxy_rpc.handle_response(
                                id,
                                Ok(ProxyResponse::GetSemanticTokens {
                                    styles: SemanticStyles {
                                        rev,
                                        path: local_path,
                                        styles,
                                        len,
                                    },
                                }),
                            );
                        }
                        Err(e) => {
                            proxy_rpc.handle_response(id, Err(e));
                        }
                    };

                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.for_request(id).get_semantic_tokens(
                    &path,
                    move |plugin_id, result| match result {
                        Ok(result) => {
                            catalog_rpc.format_semantic_tokens(
                                plugin_id,
                                result,
                                text,
                                Box::new(handle_tokens),
                            );
                        }
                        Err(e) => {
                            proxy_rpc.handle_response(id, Err(e));
                        }
                    },
                );
            }
            GetCodeActions {
                path,
                range,
                diagnostics,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.for_request(id).get_code_actions(
                    &path,
                    range,
                    diagnostics,
                    move |plugin_id, result| {
                        let result = result.map(|resp| {
                            ProxyResponse::GetCodeActionsResponse { plugin_id, resp }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetDocumentSymbols { path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc
                    .get_document_symbols(&path, move |_, result| {
                        let result = result
                            .map(|resp| ProxyResponse::GetDocumentSymbols { resp });
                        proxy_rpc.handle_response(id, result);
                    });
            }
            GetWorkspaceSymbols { query } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc
                    .get_workspace_symbols(query, move |_, result| {
                        let result = result.map(|symbols| {
                            ProxyResponse::GetWorkspaceSymbols { symbols }
                        });
                        proxy_rpc.handle_response(id, result);
                    });
            }
            GetDocumentFormatting { path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc
                    .get_document_formatting(&path, move |_, result| {
                        let result = result.map(|edits| {
                            ProxyResponse::GetDocumentFormatting { edits }
                        });
                        proxy_rpc.handle_response(id, result);
                    });
            }
            PrepareRename { path, position } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.for_request(id).prepare_rename(
                    &path,
                    position,
                    move |_, result| {
                        let result =
                            result.map(|resp| ProxyResponse::PrepareRename { resp });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            Rename {
                path,
                position,
                new_name,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.for_request(id).rename(
                    &path,
                    position,
                    new_name,
                    move |_, result| {
                        let result =
                            result.map(|edit| ProxyResponse::Rename { edit });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetFiles { .. } => {
                let workspace = self.workspace.clone();
                let proxy_rpc = self.proxy_rpc.clone();
                thread::spawn(move || {
                    let result = if let Some(workspace) = workspace {
                        let git_folder =
                            ignore::overrides::OverrideBuilder::new(&workspace)
                                .add("!.git/")
                                .map(|git_folder| git_folder.build());

                        let walker = match git_folder {
                            Ok(Ok(git_folder)) => {
                                ignore::WalkBuilder::new(&workspace)
                                    .hidden(false)
                                    .parents(false)
                                    .require_git(false)
                                    .overrides(git_folder)
                                    .build()
                            }
                            Ok(Err(err)) | Err(err) => {
                                tracing::warn!(
                                    "the files of {workspace:?} are listed without \
                                     its hidden ones: {err:#}"
                                );
                                ignore::WalkBuilder::new(&workspace)
                                    .parents(false)
                                    .require_git(false)
                                    .build()
                            }
                        };

                        let mut items = Vec::new();
                        for path in walker.filter_map(walked) {
                            if let Some(file_type) = path.file_type()
                                && file_type.is_file()
                            {
                                items.push(path.into_path());
                            }
                        }
                        Ok(ProxyResponse::GetFilesResponse { items })
                    } else {
                        Ok(ProxyResponse::GetFilesResponse { items: Vec::new() })
                    };
                    proxy_rpc.handle_response(id, result);
                });
            }
            GetOpenFilesContent {} => {
                let items = self
                    .buffers
                    .iter()
                    .filter_map(|(path, buffer)| {
                        Some(TextDocumentItem {
                            // One without a full path was told to no server when it was opened.
                            uri: Url::from_file_path(path).ok()?,
                            language_id: buffer.language_id.to_string(),
                            version: buffer.rev as i32,
                            text: buffer.get_document(),
                        })
                    })
                    .collect();
                let resp = ProxyResponse::GetOpenFilesContentResponse { items };
                self.proxy_rpc.handle_response(id, Ok(resp));
            }
            ReadDir { path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                thread::spawn(move || {
                    let path = match path {
                        rpc::proxy::PathRequest::Home => {
                            std::env::home_dir().unwrap_or(PathBuf::from("/"))
                        }
                        rpc::proxy::PathRequest::Path(path_buf) => path_buf,
                    };
                    let result = fs::read_dir(&path)
                        .map(|entries| {
                            let mut items = entries
                                .into_iter()
                                .filter_map(|entry| {
                                    entry
                                        .inspect_err(|err| {
                                            tracing::warn!(
                                                "an entry of {path:?} could not \
                                                 be read and is left out: {err:#}"
                                            )
                                        })
                                        .map(|e| FileNodeItem {
                                            path: e.path(),
                                            is_dir: e.path().is_dir(),
                                            open: false,
                                            read: false,
                                            children: HashMap::new(),
                                            children_open_count: 0,
                                        })
                                        .ok()
                                })
                                .collect::<Vec<FileNodeItem>>();

                            items.sort();

                            ProxyResponse::ReadDirResponse {
                                items,
                                dir: FileNodeItem {
                                    path: path.clone(),
                                    is_dir: path.is_dir(),
                                    read: false,
                                    open: false,
                                    children: HashMap::new(),
                                    children_open_count: 0,
                                },
                            }
                        })
                        .map_err(|e| RpcError {
                            code: 0,
                            message: format!(
                                "Error reading directory {:?}: {}",
                                path, e
                            ),
                        });
                    proxy_rpc.handle_response(id, result);
                });
            }
            Save {
                rev,
                path,
                create_parents,
                autosave,
                over,
            } => {
                let path = self.current_path(path);
                let Some(buffer) = self.buffers.get_mut(&path) else {
                    return self.respond_rpc(id, Err(not_open(&path)));
                };
                let is_new = !path.exists();
                // The report of the deletion can still be on its way.
                if autosave && is_new && buffer.mod_time.is_some() {
                    let error = RpcError {
                        code: RpcError::FILE_DELETED,
                        message: format!("{} was deleted", path.display()),
                    };
                    self.open_file_reported(path);
                    return self.respond_rpc(id, Err(error));
                }
                let result = buffer.save(rev, create_parents, &over);
                let on_disk = Some(buffer.text_from.clone());
                let written = matches!(result, Ok(Saved::Written));
                if written {
                    self.catalog_rpc
                        .did_save_text_document(&path, buffer.rope.clone());
                }
                let result = match result {
                    Ok(Saved::Written) => {
                        Ok(ProxyResponse::SaveResponse { on_disk })
                    }
                    Ok(Saved::Refused(on_disk)) => {
                        Ok(ProxyResponse::SaveRefused { on_disk })
                    }
                    // Only an app that names what it writes over knows the answers of its own.
                    Ok(Saved::Broken(message)) if over != Overwrite::Anything => {
                        Ok(ProxyResponse::SaveBroken { message, on_disk })
                    }
                    Ok(Saved::Broken(message)) => Err(RpcError { code: 0, message }),
                    Err(err) => Err(RpcError {
                        code: match err.is::<OutOfStep>() {
                            true => RpcError::OUT_OF_STEP,
                            false => 0,
                        },
                        message: err.to_string(),
                    }),
                };
                if is_new && written {
                    self.watch_open_file(&path);
                }
                if written && !self.in_workspace(&path) {
                    self.report_git_changes();
                }
                self.respond_rpc(id, result);
            }
            CheckSave { path, over } => {
                let path = self.current_path(path);
                let result = match self.buffers.get_mut(&path) {
                    Some(buffer) => match buffer.check_save(&over) {
                        Ok(None) => Ok(ProxyResponse::Success {}),
                        Ok(Some(on_disk)) => {
                            Ok(ProxyResponse::SaveRefused { on_disk })
                        }
                        Err(err) => Err(RpcError {
                            code: 0,
                            message: err.to_string(),
                        }),
                    },
                    None => Err(not_open(&path)),
                };
                self.respond_rpc(id, result);
            }
            ReadDiskText { path } => {
                let path = self.current_path(path);
                let result = match read_if_there(&path) {
                    Ok(Some(read)) => Ok(match String::from_utf8(read.bytes) {
                        Ok(content) => ProxyResponse::DiskText {
                            content,
                            on_disk: read.stamp,
                        },
                        Err(_) => ProxyResponse::DiskNotText {
                            on_disk: read.stamp,
                        },
                    }),
                    Ok(None) => Err(RpcError {
                        code: RpcError::NO_FILE,
                        message: format!("{} does not exist", path.display()),
                    }),
                    Err(err) => Err(RpcError {
                        code: 0,
                        message: err.to_string(),
                    }),
                };
                self.respond_rpc(id, result);
            }
            SaveBufferAs {
                buffer_id,
                path,
                rev,
                content,
                create_parents,
            } => {
                let mut buffer = Buffer::of_text(buffer_id, path, &content);
                buffer.rev = rev;
                // The person has chosen the file, and the dialog has asked about one that is there.
                let result = buffer.save(rev, create_parents, &Overwrite::Anything);
                let result = match result {
                    Ok(Saved::Written) => {
                        let on_disk = Some(buffer.text_from.clone());
                        self.open_buffer(buffer);
                        self.report_git_changes();
                        Ok(ProxyResponse::SaveResponse { on_disk })
                    }
                    Ok(Saved::Refused(_)) => Err("the file has changed".to_string()),
                    Ok(Saved::Broken(message)) => Err(message),
                    Err(err) => Err(err.to_string()),
                }
                .map_err(|message| RpcError { code: 0, message });
                self.respond_rpc(id, result);
            }
            CreateFile { path } => {
                let result = path
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| {
                        std::fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(path)
                    })
                    .map(|_| ProxyResponse::Success {})
                    .map_err(|e| RpcError {
                        code: 0,
                        message: e.to_string(),
                    });
                self.respond_rpc(id, result);
            }
            CreateDirectory { path } => {
                let result = std::fs::create_dir_all(path)
                    .map(|_| ProxyResponse::Success {})
                    .map_err(|e| RpcError {
                        code: 0,
                        message: e.to_string(),
                    });
                self.respond_rpc(id, result);
            }
            TrashPath { path } => {
                let result = trash::delete(path)
                    .map(|_| {
                        self.report_git_changes();
                        ProxyResponse::Success {}
                    })
                    .map_err(|e| RpcError {
                        code: 0,
                        message: e.to_string(),
                    });
                self.respond_rpc(id, result);
            }
            DuplicatePath {
                existing_path,
                new_path,
            } => {
                // We first check if the destination already exists, because copy can overwrite it
                // and that's not the default behavior we want for when a user duplicates a document.
                let result = if new_path.exists() {
                    Err(RpcError {
                        code: 0,
                        message: format!("{new_path:?} already exists"),
                    })
                } else {
                    if let Some(parent) = new_path.parent()
                        && let Err(error) = std::fs::create_dir_all(parent)
                    {
                        let result = Err(RpcError {
                            code: 0,
                            message: error.to_string(),
                        });
                        self.respond_rpc(id, result);
                        return;
                    }
                    std::fs::copy(existing_path, new_path)
                        .map(|_| ProxyResponse::Success {})
                        .map_err(|e| RpcError {
                            code: 0,
                            message: e.to_string(),
                        })
                };
                self.respond_rpc(id, result);
            }
            RenamePath { from, to } => {
                // We first check if the destination already exists, because rename can overwrite it
                // and that's not the default behavior we want for when a user renames a document.
                let result = if to.exists() {
                    Err(format!("{} already exists", to.display()))
                } else {
                    Ok(())
                };

                let result = result.and_then(|_| {
                    if let Some(parent) = to.parent() {
                        fs::create_dir_all(parent).map_err(|e| {
                            if let io::ErrorKind::AlreadyExists = e.kind() {
                                format!(
                                    "{} has a parent that is not a directory",
                                    to.display()
                                )
                            } else {
                                e.to_string()
                            }
                        })
                    } else {
                        Ok(())
                    }
                });

                let result = result.and_then(|_| {
                    self.rename(&from, &to).map_err(|e| e.to_string())
                });

                let mut renamed = Vec::new();
                let result = result
                    .map(|_| {
                        renamed = self.path_renamed(&from, &to);
                        ProxyResponse::CreatePathResponse { path: to }
                    })
                    .map_err(|message| RpcError { code: 0, message });

                self.respond_rpc(id, result);
                // Another program's change can have come just before the rename. The app knows the
                // new names only once it has the answer.
                for path in renamed {
                    self.open_file_reported(path);
                }
            }
            TestCreateAtPath { path } => {
                // This performs a best effort test to see if an attempt to create an item at
                // `path` or rename an item to `path` will succeed.
                // Currently the only conditions that are tested are that `path` doesn't already
                // exist and that `path` doesn't have a parent that exists and is not a directory.
                let result = if path.exists() {
                    Err(format!("{} already exists", path.display()))
                } else {
                    Ok(path)
                };

                let result = result
                    .and_then(|path| {
                        let parent_is_dir = path
                            .ancestors()
                            .skip(1)
                            .find(|parent| parent.exists())
                            .is_none_or(|parent| parent.is_dir());

                        if parent_is_dir {
                            Ok(ProxyResponse::Success {})
                        } else {
                            Err(format!(
                                "{} has a parent that is not a directory",
                                path.display()
                            ))
                        }
                    })
                    .map_err(|message| RpcError { code: 0, message });

                self.respond_rpc(id, result);
            }
            GetSelectionRange { positions, path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_selection_range(
                    path.as_path(),
                    positions,
                    move |_, result| {
                        let result = result.map(|ranges| {
                            ProxyResponse::GetSelectionRange { ranges }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            CodeActionResolve {
                action_item,
                plugin_id,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.for_request(id).action_resolve(
                    *action_item,
                    plugin_id,
                    move |result| {
                        let result = result.map(|item| {
                            ProxyResponse::CodeActionResolveResponse {
                                item: Box::new(item),
                            }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            DapVariable { dap_id, reference } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc
                    .dap_variable(dap_id, reference, move |result| {
                        proxy_rpc.handle_response(
                            id,
                            result.map(|resp| ProxyResponse::DapVariableResponse {
                                variables: resp,
                            }),
                        );
                    });
            }
            DapGetScopes { dap_id, frame_id } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc
                    .dap_get_scopes(dap_id, frame_id, move |result| {
                        proxy_rpc.handle_response(
                            id,
                            result.map(|resp| ProxyResponse::DapGetScopesResponse {
                                scopes: resp,
                            }),
                        );
                    });
            }
            GetCodeLens { path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc
                    .get_code_lens(&path, move |plugin_id, result| {
                        let result = result.map(|resp| {
                            ProxyResponse::GetCodeLensResponse { plugin_id, resp }
                        });
                        proxy_rpc.handle_response(id, result);
                    });
            }
            LspFoldingRange { path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_lsp_folding_range(
                    &path,
                    move |plugin_id, result| {
                        let result = result.map(|resp| {
                            ProxyResponse::LspFoldingRangeResponse {
                                plugin_id,
                                resp,
                            }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetCodeLensResolve { code_lens, path } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.get_code_lens_resolve(
                    &path,
                    &code_lens,
                    move |plugin_id, result| {
                        let result = result.map(|resp| {
                            ProxyResponse::GetCodeLensResolveResponse {
                                plugin_id,
                                resp,
                            }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GotoImplementation { path, position } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.go_to_implementation(
                    &path,
                    position,
                    move |plugin_id, result| {
                        let result = result.map(|resp| {
                            ProxyResponse::GotoImplementationResponse {
                                plugin_id,
                                resp,
                            }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            ReferencesResolve { items } => {
                let items: Vec<FileLine> = items
                    .into_iter()
                    .filter_map(|location| {
                        let Ok(path) = location.uri.to_file_path() else {
                            tracing::error!(
                                "get file path fail: {:?}",
                                location.uri
                            );
                            return None;
                        };
                        let line = location.range.start.line as usize;
                        let content = self.line_of(&path, line);
                        Some(FileLine {
                            path,
                            position: location.range.start,
                            content,
                        })
                    })
                    .collect();
                let resp = ProxyResponse::ReferencesResolveResponse { items };
                self.proxy_rpc.handle_response(id, Ok(resp));
            }
            GetDocumentHighlights { path, position } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.for_request(id).get_document_highlights(
                    &path,
                    position,
                    move |_, result| {
                        let result = result.map(|highlights| {
                            ProxyResponse::GetDocumentHighlights { highlights }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
        }
    }
}

impl Dispatcher {
    pub fn new(core_rpc: CoreRpcHandler, proxy_rpc: ProxyRpcHandler) -> Self {
        let plugin_rpc =
            PluginCatalogRpcHandler::new(core_rpc.clone(), proxy_rpc.clone());

        let file_watcher = FileWatcher::new();

        Self {
            workspace: None,
            proxy_rpc,
            core_rpc,
            catalog_rpc: plugin_rpc,
            buffers: HashMap::new(),
            awaited_in: HashMap::new(),
            renamed: HashMap::new(),
            terminals: HashMap::new(),
            file_watcher,
            last_diff: Default::default(),
            git_changes: None,
            window_id: 1,
            tab_id: 1,
        }
    }

    /// Shows in the app what git refused, in git's words.
    fn show_git_error(&self, title: &str, error: &anyhow::Error) {
        self.core_rpc.show_message(
            title.to_owned(),
            ShowMessageParams {
                typ: MessageType::ERROR,
                message: git_words(error),
            },
        );
    }

    /// The texts of the open files, by paths as git's are.
    fn open_texts(&self) -> git_patch::Open {
        let texts = self.buffers.iter();
        texts
            .map(|(path, buffer)| (plain(path), buffer.rope.clone()))
            .collect()
    }

    /// Answers a question about git from another thread, as it can take long. `ask` gets the folder
    /// and the changes that the app was told of last.
    fn ask_git(
        &self,
        id: RequestId,
        ask: impl FnOnce(&Path, &[FileDiff]) -> Result<ProxyResponse> + Send + 'static,
    ) {
        let workspace = self.workspace.clone();
        let (proxy_rpc, last_diff) =
            (self.proxy_rpc.clone(), self.last_diff.clone());
        thread::spawn(move || {
            let answer = workspace
                .ok_or_else(|| anyhow!("No folder is open"))
                .and_then(|workspace| {
                    let known = last_diff.lock().diffs.clone();
                    ask(&workspace, &known)
                });
            proxy_rpc.handle_response(id, answer.map_err(|error| git_error(&error)));
        });
    }

    /// Changes the repository, one change after another in the order they were asked for: git would
    /// refuse the second of two at once. The app knows of the new state before it has the answer, also
    /// after a failure, as a hook can have changed files before it.
    fn change_git(
        &mut self,
        id: RequestId,
        change: impl FnOnce(&Path) -> Result<()> + Send + 'static,
    ) {
        let Some(workspace) = self.workspace.clone() else {
            let error = git_error(&anyhow!("No folder is open"));
            return self.respond_rpc(id, Err(error));
        };
        let (core_rpc, proxy_rpc) = (self.core_rpc.clone(), self.proxy_rpc.clone());
        let last_diff = self.last_diff.clone();
        let changes = self.git_changes.get_or_insert_with(|| {
            let (sender, receiver) = crossbeam_channel::unbounded::<GitChange>();
            thread::spawn(move || receiver.into_iter().for_each(|change| change()));
            sender
        });
        let sent = changes.send(Box::new(move || {
            let changed = change(&workspace);
            report_git_changes(&workspace, &core_rpc, &last_diff);
            core_rpc.patches_changed();
            let answer = changed.map(|()| ProxyResponse::Success {});
            proxy_rpc.handle_response(id, answer.map_err(|error| git_error(&error)));
        }));
        if sent.is_err() {
            tracing::error!("The thread that changes the repository has ended");
        }
    }

    /// Tells the app of git's state, which no watch does for what is outside the workspace.
    fn report_git_changes(&self) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let core_rpc = self.core_rpc.clone();
        let last_diff = self.last_diff.clone();
        thread::spawn(move || {
            report_git_changes(&workspace, &core_rpc, &last_diff);
        });
    }

    /// Tells the app what has become of an open file, once a report of it, or of a folder it is in,
    /// has come.
    fn open_file_reported(&mut self, path: PathBuf) {
        let Some(deleted) = self.buffers.get(&path).map(|buffer| buffer.deleted)
        else {
            return;
        };
        let is_file = path.is_file();
        // inotify watches the file and not its name, so a new file of that name is not heard.
        let by_name = cfg!(target_os = "macos");
        if deleted || !is_file || !(by_name || self.in_workspace(&path)) {
            self.watch_open_file(&path);
        }
        let Some(buffer) = self.buffers.get_mut(&path) else {
            return;
        };
        if is_file && !deleted && get_mod_time(&path) == buffer.mod_time {
            return;
        }
        match read_if_there(&path) {
            Ok(Some(read)) => {
                buffer.mod_time = read.mod_time;
                buffer.deleted = false;
                let content = match String::from_utf8(read.bytes) {
                    Ok(content) => FileChanged::Change(content),
                    // The app is told that it is no text, which is all there is to say.
                    Err(_) => FileChanged::Unreadable,
                };
                self.core_rpc.open_file_changed(path, content, read.stamp);
            }
            Ok(None) if buffer.mod_time.is_some() && !deleted => {
                buffer.deleted = true;
                self.core_rpc.open_file_changed(
                    path,
                    FileChanged::Delete,
                    DiskStamp::NoFile,
                );
            }
            Ok(None) => {}
            Err(err) => {
                tracing::error!(
                    "Failed to re-read file {path:?} after change notification: {err}"
                );
            }
        }
    }

    fn tell_opened(&self, buffer: &Buffer) {
        self.catalog_rpc.did_open_document(
            &buffer.path,
            buffer.language_id.to_string(),
            buffer.rev as i32,
            buffer.rope.to_string(),
        );
    }

    /// Goes on with `buffer` as the file at its path, in place of one that was there before.
    fn open_buffer(&mut self, buffer: Buffer) {
        let path = buffer.path.clone();
        self.renamed.remove(&path);
        if let Some(dropped) = self.buffers.remove(&path) {
            let language_id = dropped.language_id.to_string();
            self.catalog_rpc.did_close_document(&path, language_id);
        }
        self.tell_opened(&buffer);
        self.buffers.insert(path.clone(), buffer);
        self.watch_open_file(&path);
    }

    /// Renames a file, or a folder that open files can be in.
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let open: Vec<_> = self
            .buffers
            .keys()
            .filter(|path| path.starts_with(from))
            .cloned()
            .collect();
        // The watches of the open files name the paths that are about to change.
        for path in &open {
            self.unwatch_open_file(path);
        }
        let result = fs::rename(from, to);
        if result.is_err() {
            for path in open {
                self.watch_open_file(&path);
                self.open_file_reported(path);
            }
        }
        result
    }

    /// Goes on with the open files at or in `from` under their new paths, and returns those.
    fn path_renamed(&mut self, from: &Path, to: &Path) -> Vec<PathBuf> {
        let moved: Vec<_> = self
            .buffers
            .keys()
            .filter_map(|path| {
                Some((path.clone(), path_after_rename(path, from, to)?))
            })
            .collect();
        let mut renamed = Vec::new();
        for (old, new) in moved {
            let Some(mut buffer) = self.buffers.remove(&old) else {
                continue;
            };
            let language_id = buffer.language_id.to_string();
            self.catalog_rpc.did_close_document(&old, language_id);
            buffer.set_path(new.clone());
            self.open_buffer(buffer);
            self.renamed.insert(old, new.clone());
            renamed.push(new);
        }
        renamed
    }

    /// The path that the open file at `path` has now.
    fn current_path(&self, mut path: PathBuf) -> PathBuf {
        while let Some(new) = self.renamed.get(&path) {
            path.clone_from(new);
        }
        path
    }

    fn in_workspace(&self, path: &Path) -> bool {
        self.workspace.as_ref().is_some_and(|w| path.starts_with(w))
    }

    /// Watches an open file, or watches it again once it has come or gone. For one that is gone
    /// the nearest folder above it is watched, unless the workspace is, which it is in.
    fn watch_open_file(&mut self, path: &Path) {
        self.unwatch_open_file(path);
        if path.exists() {
            self.file_watcher.watch(path, false, OPEN_FILE_EVENT_TOKEN);
            return;
        }
        if self.in_workspace(path) {
            return;
        }
        if let Some(folder) = folder_to_await_in(path) {
            self.file_watcher
                .watch(folder, false, OPEN_FILE_EVENT_TOKEN);
            self.awaited_in
                .insert(path.to_path_buf(), folder.to_path_buf());
        }
        // It can have come before the folder was watched.
        if path.exists() {
            let path = path.to_path_buf();
            self.proxy_rpc
                .notification(ProxyNotification::OpenFileChanged { path });
        }
    }

    fn unwatch_open_file(&mut self, path: &Path) {
        self.file_watcher.unwatch(path, OPEN_FILE_EVENT_TOKEN);
        if let Some(folder) = self.awaited_in.remove(path) {
            self.file_watcher.unwatch(&folder, OPEN_FILE_EVENT_TOKEN);
        }
    }

    fn respond_rpc(&self, id: RequestId, result: Result<ProxyResponse, RpcError>) {
        self.proxy_rpc.handle_response(id, result);
    }

    /// The buffer of an app's document. The path can be the old one of a renamed file. A later
    /// opening of the same file has another id, and nothing of the earlier one is for it.
    fn open_buffer_of(&mut self, id: BufferId, path: &Path) -> Option<&mut Buffer> {
        let path = self.current_path(path.to_path_buf());
        self.buffers.get_mut(&path).filter(|it| it.id == id)
    }

    /// Forgets an open file: nobody edits it, and what the servers know of it is what is on disk.
    fn close_buffer(&mut self, path: &Path) {
        let Some(buffer) = self.buffers.remove(path) else {
            return;
        };
        self.unwatch_open_file(path);
        self.renamed.retain(|_, new| new != path);
        self.catalog_rpc
            .did_close_document(path, buffer.language_id.to_string());
    }

    /// A line of a file, of its text here when it is open. Empty when there is none: the file can be
    /// shorter than the server knows, or gone.
    fn line_of(&self, path: &Path, line: usize) -> String {
        if let Some(buffer) = self.buffers.get(path) {
            let line = buffer.rope.lines_raw(..).nth(line);
            return line.unwrap_or_default().into_owned();
        }
        match read_if_there(path) {
            Ok(Some(read)) => {
                let text = String::from_utf8_lossy(&read.bytes);
                let line = text.split_inclusive('\n').nth(line);
                line.unwrap_or_default().to_string()
            }
            Ok(None) => String::new(),
            Err(err) => {
                tracing::warn!("a line of {path:?} is not known: {err:#}");
                String::new()
            }
        }
    }
}

/// The nearest folder above `path` that is there. On macOS a watched folder reports all that is
/// below it, so none right under the root is taken, except the file's own.
fn folder_to_await_in(path: &Path) -> Option<&Path> {
    let folder = path.ancestors().skip(1).find(|folder| folder.is_dir())?;
    let is_own = path.parent() == Some(folder);
    let depth = folder
        .components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .count();
    (is_own || depth > 1).then_some(folder)
}

/// What git, or the rules over it, have said against a request.
fn git_error(error: &anyhow::Error) -> RpcError {
    let is_refused = error.downcast_ref::<Refused>().is_some();
    RpcError {
        code: match is_refused {
            true => RpcError::REFUSED_BY_GIT,
            false => 0,
        },
        message: git_words(error),
    }
}

/// The error with its causes, in git's words.
fn git_words(error: &anyhow::Error) -> String {
    let words: Vec<_> = error
        .chain()
        .map(|cause| match cause.downcast_ref::<git2::Error>() {
            // It would add its class and code, which say nothing to a reader.
            Some(error) => error.message().to_string(),
            None => cause.to_string(),
        })
        .collect();
    words.join(": ")
}

fn not_open(path: &Path) -> RpcError {
    RpcError {
        code: 0,
        message: format!("{} is not open", path.display()),
    }
}

/// What the app is told of once it has been quiet for a while.
enum Change {
    /// What git says can be another.
    Git,
    /// The explorer has to read its folders again.
    Explorer,
    /// The copy that a save makes and removes, and whether it has just been made. The explorer
    /// hears of one that stays.
    Copy(PathBuf, bool),
}

struct FileWatchNotifier {
    core_rpc: CoreRpcHandler,
    changed_files: Sender<PathBuf>,
    workspace: Option<PathBuf>,
    /// The folder of the workspace's repository, with no link in it.
    repository: Option<PathBuf>,
    /// The folders that git keeps for the workspace: its own, and the one with its branches.
    git_folders: Vec<PathBuf>,
    workspace_fs_change_handler: Arc<Mutex<Option<Sender<Change>>>>,
    /// The copies of saves that have outlived them, so the explorer can show them.
    copies_that_stay: Arc<Mutex<HashSet<PathBuf>>>,
    last_diff: Arc<Mutex<DiffInfo>>,
}

impl Notify for FileWatchNotifier {
    fn notify(&self, events: Vec<(WatchToken, notify::Event)>) {
        self.handle_fs_events(events);
    }
}

impl FileWatchNotifier {
    fn new(
        workspace: Option<PathBuf>,
        core_rpc: CoreRpcHandler,
        proxy_rpc: ProxyRpcHandler,
        last_diff: Arc<Mutex<DiffInfo>>,
    ) -> Self {
        let found = workspace.as_deref().and_then(|workspace| {
            git_or_log(
                "open the repository",
                workspace,
                WorkspaceRepository::of(workspace),
            )
        });
        let repository = found.as_ref().map(|found| without_links(&found.root));
        let git_folders = found.map_or_else(Vec::new, |found| {
            let (own, common) = git_folders(&found.repo);
            vec![own, common]
        });
        Self {
            workspace,
            repository,
            git_folders,
            core_rpc,
            changed_files: when_quiet(move |path| {
                proxy_rpc.notification(ProxyNotification::OpenFileChanged { path });
            }),
            workspace_fs_change_handler: Arc::new(Mutex::new(None)),
            copies_that_stay: Default::default(),
            last_diff,
        }
    }

    fn handle_fs_events(&self, events: Vec<(WatchToken, notify::Event)>) {
        for (token, event) in events {
            match token {
                OPEN_FILE_EVENT_TOKEN => self.handle_open_file_fs_event(event),
                WORKSPACE_EVENT_TOKEN => self.handle_workspace_fs_event(event),
                GIT_EVENT_TOKEN if self.is_news_of_git(&event) => {
                    self.tell_soon(vec![Change::Git]);
                }
                _ => {}
            }
        }
    }

    fn handle_open_file_fs_event(&self, event: notify::Event) {
        let kind = event.kind;
        if kind.is_create() || kind.is_modify() || kind.is_remove() {
            for path in event.paths {
                let is_in = |folder: &Option<PathBuf>, path: &Path| {
                    folder.as_ref().is_some_and(|f| path.starts_with(f))
                };
                if !is_in(&self.workspace, &path)
                    && is_in(&self.repository, &without_links(&path))
                {
                    self.tell_soon(vec![Change::Git]);
                }
                self.open_file_reported(path);
            }
        }
    }

    /// Passes on that a file which can be open has changed, or a folder that can hold one.
    fn open_file_reported(&self, path: PathBuf) {
        if let Err(err) = self.changed_files.send(path) {
            tracing::error!("{:?}", err);
        }
    }

    fn handle_workspace_fs_event(&self, event: notify::Event) {
        let explorer_change = match &event.kind {
            notify::EventKind::Create(_)
            | notify::EventKind::Remove(_)
            | notify::EventKind::Modify(notify::event::ModifyKind::Name(_)) => true,
            notify::EventKind::Modify(_) => false,
            _ => return,
        };
        if explorer_change {
            // A folder that is moved says nothing of the files in it.
            for path in &event.paths {
                self.open_file_reported(path.clone());
            }
        }

        let is_copies =
            !event.paths.is_empty() && event.paths.iter().all(|p| disk::is_copy(p));
        let mut changes = Vec::new();
        if self.is_news_of_git(&event) {
            changes.push(Change::Git);
        }
        if explorer_change && is_copies {
            let is_made = event.kind.is_create();
            let of = |path| Change::Copy(path, is_made);
            changes.extend(event.paths.into_iter().map(of));
        } else if explorer_change {
            changes.push(Change::Explorer);
        }
        if !changes.is_empty() {
            self.tell_soon(changes);
        }
    }

    /// Whether git can say something else after `event`, in its folder or out of it.
    fn is_news_of_git(&self, event: &notify::Event) -> bool {
        use notify::{EventKind, event::ModifyKind};
        let is_written = matches!(event.kind, EventKind::Modify(ref kind)
            if !matches!(kind, ModifyKind::Name(_)));
        event.paths.is_empty()
            || event.paths.iter().any(|path| {
                let known = self
                    .git_folders
                    .iter()
                    .find_map(|folder| path.strip_prefix(folder).ok());
                let Some(inside) = known.or_else(|| {
                    let mut parts = path.components();
                    parts
                        .any(|part| part.as_os_str() == ".git")
                        .then_some(parts.as_path())
                }) else {
                    return true;
                };
                // A watcher can tell of a folder too when something in it is new, and that can be late.
                is_news_in_git_folder(inside) && !(is_written && path.is_dir())
            })
    }

    /// Tells the app of `changes` once no more has come for a while.
    fn tell_soon(&self, changes: Vec<Change>) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let send = |sender: &Sender<Change>| {
            for change in changes {
                if let Err(err) = sender.send(change) {
                    tracing::error!("{:?}", err);
                }
            }
        };

        let mut handler = self.workspace_fs_change_handler.lock();
        if let Some(sender) = handler.as_mut() {
            send(sender);
            return;
        }
        let (sender, receiver) = crossbeam_channel::unbounded();
        send(&sender);

        let local_handler = self.workspace_fs_change_handler.clone();
        let core_rpc = self.core_rpc.clone();
        let last_diff = self.last_diff.clone();
        let copies_that_stay = self.copies_that_stay.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(500));

            {
                local_handler.lock().take();
            }

            let mut git_change = false;
            let mut explorer_change = false;
            let mut copies = HashMap::new();
            for change in receiver {
                match change {
                    Change::Git => git_change = true,
                    Change::Explorer => explorer_change = true,
                    Change::Copy(path, is_made) => {
                        copies.entry(path).or_insert(is_made);
                    }
                }
            }
            // One that has come and gone since was never seen. macOS tells of a removal together
            // with the creation, however long ago that was.
            let mut stay = copies_that_stay.lock();
            for (path, is_made) in copies {
                let was_there = stay.remove(&path) || !is_made;
                let is_there = path.exists();
                explorer_change |= was_there || is_there;
                if is_there {
                    stay.insert(path);
                }
            }
            drop(stay);
            if explorer_change {
                core_rpc.workspace_file_change();
            }
            if git_change {
                report_git_changes(&workspace, &core_rpc, &last_diff);
                core_rpc.patches_changed();
            }
        });
        *handler = Some(sender);
    }
}

/// Where the links in `path` lead, as far as it is there.
fn without_links(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|above| {
            let rest = path.strip_prefix(above).ok()?;
            let above = above.canonicalize().ok()?;
            // Joined with nothing, the path of a file would end in a slash.
            Some(above.join(rest).components().collect())
        })
        .unwrap_or_else(|| path.to_path_buf())
}

/// Whether git can say something else once `path` in its folder is another: not for its objects,
/// logs and lock files.
fn is_news_in_git_folder(path: &Path) -> bool {
    if path
        .extension()
        .is_some_and(|extension| extension == "lock")
    {
        return false;
    }
    let mut above = None;
    for part in path.iter().filter_map(|part| part.to_str()) {
        // The folders in these two have names from outside git.
        let is_gits = !matches!(above, Some("modules" | "worktrees"));
        match part {
            "refs" | "info" | "rebase-merge" | "rebase-apply" if is_gits => {
                return true;
            }
            "objects" | "logs" if is_gits => return false,
            _ => above = Some(part),
        }
    }
    above.is_none_or(|name| {
        name.ends_with("HEAD") || matches!(name, "index" | "packed-refs" | "config")
    })
}

fn watch_workspace(watcher: &mut FileWatcher, workspace: &Path) {
    watcher.watch(workspace, true, WORKSPACE_EVENT_TOKEN);
    for (path, recursive) in git_folders_outside(workspace) {
        watcher.watch(&path, recursive, GIT_EVENT_TOKEN);
    }
}

/// Tells the app of git's state if it is another than the app was told last.
fn report_git_changes(
    workspace: &Path,
    core_rpc: &CoreRpcHandler,
    last_diff: &Mutex<DiffInfo>,
) {
    // Taken before the look at git, so that the last to look is the last to tell.
    let mut last_diff = last_diff.lock();
    if let Some(diff) = git_diff_new(workspace)
        && diff != *last_diff
    {
        core_rpc.diff_info(diff.clone());
        *last_diff = diff;
    }
}

/// The entry of a walk through folders, or `None` with the error logged for one that could not
/// be read. One that is gone, as an open file that was deleted, is no failure: DEBUG.
fn walked(
    entry: Result<ignore::DirEntry, ignore::Error>,
) -> Option<ignore::DirEntry> {
    match entry {
        Ok(entry) => Some(entry),
        Err(err) => {
            let is_gone = err
                .io_error()
                .is_some_and(|err| err.kind() == io::ErrorKind::NotFound);
            if is_gone {
                tracing::debug!("a path is left out of the walk: {err:#}");
            } else {
                tracing::warn!("a path is left out of the walk: {err:#}");
            }
            None
        }
    }
}

/// Reads the file at `path`. `None` when there is none, also when it goes just before the read.
fn read_if_there(path: &Path) -> std::io::Result<Option<disk::OnDisk>> {
    match disk::read(path) {
        Ok(read) => Ok(Some(read)),
        Err(_) if !path.is_file() => Ok(None),
        Err(err) => Err(err),
    }
}

fn search_in_path(
    id: u64,
    current_id: &AtomicU64,
    paths: impl Iterator<Item = PathBuf>,
    pattern: &str,
    case_sensitive: bool,
    whole_word: bool,
    is_regex: bool,
) -> Result<ProxyResponse, RpcError> {
    let mut matches = IndexMap::new();
    let build = |without_break: bool| {
        let mut matcher = RegexMatcherBuilder::new();
        matcher.case_insensitive(!case_sensitive).word(whole_word);
        if without_break {
            matcher.crlf(true).multi_line(true);
        }
        if is_regex {
            matcher.build(pattern)
        } else {
            matcher.build_literals(&[&regex::escape(pattern)])
        }
    };
    let names_a_break = is_regex && is_multiline_regex(pattern);
    let matcher = match names_a_break {
        true => build(false),
        // Refused for a pattern that has a break in another way.
        false => build(true).or_else(|_| build(false)),
    };
    let matcher = matcher.map_err(|err| RpcError {
        code: 0,
        message: format!("can't build matcher: {err}"),
    })?;
    let mut searcher = SearcherBuilder::new()
        .line_terminator(match names_a_break {
            true => LineTerminator::default(),
            false => LineTerminator::crlf(),
        })
        .build();

    for path in paths {
        if current_id.load(Ordering::SeqCst) != id {
            return Err(RpcError {
                code: 0,
                message: "expired search job".to_string(),
            });
        }

        if path.is_file() {
            let mut line_matches = Vec::new();
            if let Err(err) = searcher.search_path(
                &matcher,
                path.clone(),
                UTF8(|lnum, line| {
                    if current_id.load(Ordering::SeqCst) != id {
                        return Ok(false);
                    }

                    let content = line.strip_suffix('\n').unwrap_or(line);
                    let content = match names_a_break {
                        true => content,
                        false => content.strip_suffix('\r').unwrap_or(content),
                    };
                    let Some(found) = matcher.find(content.as_bytes())? else {
                        return Ok(true);
                    };
                    // A regex can go by bytes.
                    let is_edge = |at: &usize| line.is_char_boundary(*at);
                    let start = (0..=found.start()).rev().find(is_edge);
                    let end = (found.end()..=line.len()).find(is_edge);
                    let mut mymatch = start.unwrap_or(0)..end.unwrap_or(line.len());
                    let line = if line.len() > 200 {
                        // Shorten the line to avoid sending over absurdly long-lines
                        // (such as in minified javascript)
                        let left_keep = line[..mymatch.start]
                            .chars()
                            .rev()
                            .take(100)
                            .map(|c| c.len_utf8())
                            .sum::<usize>();
                        let right_keep = line[mymatch.end..]
                            .chars()
                            .take(100)
                            .map(|c| c.len_utf8())
                            .sum::<usize>();
                        let display_range =
                            mymatch.start - left_keep..mymatch.end + right_keep;
                        let shown = line[display_range].to_string();
                        mymatch = left_keep..left_keep + mymatch.len();
                        shown
                    } else {
                        line.to_string()
                    };
                    line_matches.push(SearchMatch {
                        line: lnum as usize,
                        start: mymatch.start,
                        end: mymatch.end,
                        line_content: line,
                    });
                    Ok(true)
                }),
            ) {
                {
                    tracing::warn!("{path:?} could not be searched: {err:#}");
                }
            }
            if !line_matches.is_empty() {
                matches.insert(path.clone(), line_matches);
            }
        }
    }

    Ok(ProxyResponse::GlobalSearchResponse { matches })
}

#[cfg(test)]
mod logged_tests;

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::{Arc, mpsc},
        thread,
        time::Duration,
    };

    use floem_rope::{Rope, RopeDelta};
    use lsp_types::{
        Command, InlineCompletionTriggerKind, Location, Position, Range, Url,
    };
    use parking_lot::Mutex;
    use rpc::{
        RpcError,
        buffer::BufferId,
        core::{CoreNotification, CoreRpc, CoreRpcHandler},
        disk::Overwrite,
        file::PathObject,
        proxy::{
            PathRequest, ProxyHandler, ProxyNotification, ProxyRequest,
            ProxyResponse, ProxyRpcHandler,
        },
        source_control::DiffInfo,
    };

    use super::{
        Dispatcher, FileWatchNotifier, FileWatcher, GIT_EVENT_TOKEN, Notify,
        OPEN_FILE_EVENT_TOKEN, WORKSPACE_EVENT_TOKEN, WatchToken, file_get_head,
        folder_to_await_in, git_diff_new, git_folders_outside, watch_workspace,
    };
    use crate::git_tests::{commit_all, opened, repository};

    /// Runs a proxy that has no plugin and no workspace.
    fn proxy() -> ProxyRpcHandler {
        let proxy_rpc = ProxyRpcHandler::new();
        let mut dispatcher =
            Dispatcher::new(CoreRpcHandler::new(), proxy_rpc.clone());
        let rpc = proxy_rpc.clone();
        thread::spawn(move || rpc.mainloop(&mut dispatcher));
        proxy_rpc
    }

    fn answer(
        proxy: &ProxyRpcHandler,
        request: ProxyRequest,
    ) -> Option<Result<ProxyResponse, RpcError>> {
        let (sender, receiver) = mpsc::channel();
        proxy.request_async(request, move |result| {
            let _ = sender.send(result);
        });
        receiver.recv_timeout(Duration::from_secs(10)).ok()
    }

    fn assert_answers(proxy: &ProxyRpcHandler, after: &str) {
        let answer = answer(proxy, ProxyRequest::GetOpenFilesContent {});
        assert!(
            matches!(
                answer,
                Some(Ok(ProxyResponse::GetOpenFilesContentResponse { .. }))
            ),
            "the proxy answers after {after}"
        );
    }

    #[test]
    fn a_request_of_a_file_that_is_not_open_leaves_the_proxy_running() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("not/there.txt");
        let position = Position::new(3, 3);
        let location = Location::new(
            Url::from_file_path(&path).unwrap(),
            Range::new(position, position),
        );
        use ProxyRequest::*;
        let p = || path.clone();
        let mut requests = vec![
            BufferHead { path: p() },
            GetHover {
                request_id: 1,
                path: p(),
                position,
            },
            GetSelectionRange {
                path: p(),
                positions: vec![position],
            },
            GitPatch { path: Some(p()) },
            GitLineChanges { path: p() },
            GitStage {
                paths: vec![p()],
                is_staged: true,
            },
            GitCommit {
                message: String::new(),
            },
            GitThrowAway { paths: vec![p()] },
            GitGetRemoteFileUrl { file: p() },
            GetReferences {
                path: p(),
                position,
            },
            GotoImplementation {
                path: p(),
                position,
            },
            GetDefinition {
                request_id: 1,
                path: p(),
                position,
            },
            ShowCallHierarchy {
                path: p(),
                position,
            },
            GetTypeDefinition {
                request_id: 1,
                path: p(),
                position,
            },
            GetInlayHints { path: p() },
            GetInlineCompletions {
                path: p(),
                position,
                trigger_kind: InlineCompletionTriggerKind::Invoked,
            },
            GetSemanticTokens { path: p() },
            LspFoldingRange { path: p() },
            PrepareRename {
                path: p(),
                position,
            },
            Rename {
                path: p(),
                position,
                new_name: "new".to_string(),
            },
            GetCompletions {
                path: p(),
                position,
                typed: None,
            },
            GetSignature {
                path: p(),
                position,
                typed: None,
            },
            GetAbilities { path: p() },
            ExecuteCommand {
                plugin_id: rpc::plugin::PluginId(1),
                command: Command::default(),
            },
            GetCodeActions {
                path: p(),
                range: Range::new(position, position),
                diagnostics: Vec::new(),
            },
            GetCodeLens { path: p() },
            GetDocumentSymbols { path: p() },
            GetDocumentFormatting { path: p() },
            ReadDir {
                path: PathRequest::Path(p()),
            },
            Save {
                rev: 1,
                path: p(),
                create_parents: true,
                autosave: false,
                over: Overwrite::Nothing,
            },
            Save {
                rev: 1,
                path: p(),
                create_parents: true,
                autosave: true,
                over: Overwrite::Nothing,
            },
            CreateFile {
                path: Path::new("").to_path_buf(),
            },
            DuplicatePath {
                existing_path: p(),
                new_path: p(),
            },
            RenamePath {
                from: p(),
                to: p().with_extension("new"),
            },
            TestCreateAtPath { path: p() },
            GetDocumentHighlights {
                path: p(),
                position,
            },
            ReferencesResolve {
                items: vec![location],
            },
            SaveBufferAs {
                buffer_id: BufferId::next(),
                path: p(),
                rev: 1,
                content: "text".to_string(),
                create_parents: false,
            },
        ];
        // The macOS trash is the Finder's, which a test must not ask.
        if cfg!(not(target_os = "macos")) {
            requests.push(TrashPath { path: p() });
        }
        for request in requests {
            let name = format!("{request:?}");
            let proxy = proxy();
            proxy.request_async(request, |_| {});
            assert_answers(&proxy, &name);
            proxy.shutdown();
        }
    }

    /// A request can be on its way while the file is renamed.
    #[test]
    fn requests_by_the_old_name_of_a_renamed_file_reach_it() {
        let folder = tempfile::tempdir().unwrap();
        let (old, new) = (folder.path().join("a.txt"), folder.path().join("z.txt"));
        std::fs::write(&old, "alpha\n").unwrap();
        let proxy = proxy();
        let ask = |request| answer(&proxy, request).expect("an answer").unwrap();
        ask(ProxyRequest::NewBuffer {
            buffer_id: BufferId::next(),
            path: old.clone(),
        });
        ask(ProxyRequest::RenamePath {
            from: old.clone(),
            to: new.clone(),
        });
        std::fs::write(&new, "theirs\n").unwrap();
        let save = || ProxyRequest::Save {
            rev: 1,
            path: old.clone(),
            create_parents: true,
            autosave: false,
            over: Overwrite::Nothing,
        };
        assert!(matches!(ask(save()), ProxyResponse::SaveRefused { .. }));
        let check = ProxyRequest::CheckSave {
            path: old.clone(),
            over: Overwrite::Nothing,
        };
        assert!(matches!(ask(check), ProxyResponse::SaveRefused { .. }));
        let read = ask(ProxyRequest::ReadDiskText { path: old.clone() });
        let ProxyResponse::DiskText { content, on_disk } = read else {
            panic!("{read:?}");
        };
        assert_eq!(content, "theirs\n");
        proxy.notification(ProxyNotification::TextComesFrom {
            path: old.clone(),
            on_disk,
        });
        assert!(matches!(ask(save()), ProxyResponse::SaveResponse { .. }));
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "alpha\n");
    }

    /// The numbers and the texts of the open files.
    fn open_texts(proxy: &ProxyRpcHandler) -> Vec<(i32, String)> {
        let request = ProxyRequest::GetOpenFilesContent {};
        let Some(Ok(ProxyResponse::GetOpenFilesContentResponse { items })) =
            answer(proxy, request)
        else {
            panic!("the open files");
        };
        let items = items.into_iter();
        items.map(|item| (item.version, item.text)).collect()
    }

    #[test]
    fn an_edit_that_does_not_follow_asks_once_for_the_whole_text() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        let (core, proxy) = (CoreRpcHandler::new(), ProxyRpcHandler::new());
        let mut dispatcher = Dispatcher::new(core.clone(), proxy.clone());
        let rpc = proxy.clone();
        thread::spawn(move || rpc.mainloop(&mut dispatcher));
        let open = |buffer_id| {
            let path = path.clone();
            let answer = answer(&proxy, ProxyRequest::NewBuffer { buffer_id, path });
            assert!(matches!(
                answer,
                Some(Ok(ProxyResponse::NewBufferResponse { rev: 1, .. }))
            ));
        };
        let edit = |buffer_id, text: &str, len, rev| {
            proxy.notification(ProxyNotification::Update {
                buffer_id,
                path: path.clone(),
                deltas: vec![RopeDelta::simple_edit(0..0, Rope::from(text), len)],
                rev,
            });
        };
        let id = BufferId::next();
        open(id);
        edit(id, "1", 5, 2);
        assert_eq!(open_texts(&proxy), [(2, "1alpha".to_string())]);
        // The third is lost.
        edit(id, "3", 7, 4);
        edit(id, "4", 8, 5);
        assert_eq!(open_texts(&proxy), [(2, "1alpha".to_string())]);
        let asked = || {
            let told = core.rx().try_iter().filter(|rpc| match rpc {
                CoreRpc::Notification(it) => {
                    matches!(&**it, CoreNotification::TextNeeded { path: of } if *of == path)
                }
                _ => false,
            });
            told.count()
        };
        assert_eq!(asked(), 1);
        proxy.notification(ProxyNotification::SetText {
            buffer_id: id,
            path: path.clone(),
            text: "4321alpha".into(),
            rev: 6,
        });
        edit(id, "5", 9, 7);
        assert_eq!(open_texts(&proxy), [(7, "54321alpha".to_string())]);
        assert_eq!(asked(), 0);

        // Another opening of the same file is on its own.
        let second = BufferId::next();
        open(second);
        let path = path.clone();
        proxy.notification(ProxyNotification::CloseBuffer {
            buffer_id: id,
            path: path.clone(),
        });
        assert_eq!(open_texts(&proxy), [(1, "alpha".to_string())]);
        proxy.notification(ProxyNotification::CloseBuffer {
            buffer_id: second,
            path,
        });
        assert_eq!(open_texts(&proxy), []);
        proxy.shutdown();
    }

    #[test]
    fn a_file_that_cannot_be_read_as_text_is_not_opened() {
        let folder = tempfile::tempdir().unwrap();
        let proxy = proxy();
        std::fs::write(folder.path().join("a.bin"), [0xff, 0x00]).unwrap();
        let open = |name: &str| {
            let path = folder.path().join(name);
            let buffer_id = BufferId::next();
            answer(&proxy, ProxyRequest::NewBuffer { buffer_id, path }).unwrap()
        };
        assert_eq!(open("a.bin").unwrap_err().code, RpcError::NOT_TEXT);
        assert_eq!(open("").unwrap_err().code, 0);
        assert_eq!(open_texts(&proxy), []);
        proxy.shutdown();
    }

    /// A list of places must not open the files: the servers would not be told, and nobody would
    /// close them.
    #[test]
    fn the_lines_of_places_open_no_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "one\ntwo\n").unwrap();
        let proxy = proxy();
        let place = |line| {
            let position = Position::new(line, 0);
            Location::new(
                Url::from_file_path(&path).unwrap(),
                Range::new(position, position),
            )
        };
        let items = vec![place(1), place(7)];
        let lines = answer(&proxy, ProxyRequest::ReferencesResolve { items });
        let Some(Ok(ProxyResponse::ReferencesResolveResponse { items })) = lines
        else {
            panic!("the lines");
        };
        let lines: Vec<_> = items.iter().map(|it| it.content.as_str()).collect();
        assert_eq!(lines, ["two\n", ""]);
        assert_eq!(open_texts(&proxy), []);
        proxy.shutdown();
    }

    /// Each save makes one and removes it, and the explorer reads its folders again when it is told.
    #[test]
    fn the_explorer_hears_of_a_copy_only_if_it_stays_or_was_there() {
        use notify::{
            Event, EventKind,
            event::{CreateKind, RemoveKind},
        };
        let folder = tempfile::tempdir().unwrap();
        let copy = folder.path().join("a.txt.aigent-copy");
        let made = || Event::new(EventKind::Create(CreateKind::File));
        let removed = || Event::new(EventKind::Remove(RemoveKind::File));
        let hears = |events: Vec<Event>| {
            let core_rpc = CoreRpcHandler::new();
            let notifier = FileWatchNotifier::new(
                Some(folder.path().to_path_buf()),
                core_rpc.clone(),
                ProxyRpcHandler::new(),
                Default::default(),
            );
            for event in events {
                notifier.handle_workspace_fs_event(event.add_path(copy.clone()));
            }
            let end = std::time::Instant::now() + Duration::from_millis(1500);
            while let Ok(rpc) = core_rpc.rx().recv_deadline(end) {
                if let CoreRpc::Notification(rpc) = rpc
                    && matches!(*rpc, CoreNotification::WorkspaceFileChange)
                {
                    return true;
                }
            }
            false
        };
        assert!(!hears(vec![made(), removed()]), "it came and went");
        assert!(hears(vec![removed()]), "it was there before");
        std::fs::write(&copy, "alpha").unwrap();
        assert!(hears(vec![made()]), "it stays");
    }

    #[test]
    fn a_file_that_is_gone_is_awaited_in_no_folder_right_under_the_root() {
        let folder = tempfile::tempdir().unwrap();
        let awaited = |path: &str| {
            let path = folder.path().join(path);
            let found = folder_to_await_in(&path).map(Path::to_path_buf);
            (found, folder.path().to_path_buf())
        };
        let (found, there) = awaited("a.txt");
        assert_eq!(found, Some(there));
        let (found, there) = awaited("not/there/a.txt");
        assert_eq!(found, Some(there));
        let root = folder.path().ancestors().last().unwrap();
        let far = root.join("lapce-not-there/deep/a.txt");
        assert_eq!(folder_to_await_in(&far), None);
        assert_eq!(folder_to_await_in(&root.join("a.txt")), Some(root));
    }

    #[test]
    fn a_save_of_a_file_that_is_not_open_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let proxy = proxy();
        for request in [
            ProxyRequest::Save {
                rev: 1,
                path: path.clone(),
                create_parents: true,
                autosave: false,
                over: Overwrite::Nothing,
            },
            ProxyRequest::GetInlayHints { path: path.clone() },
            ProxyRequest::GetSemanticTokens { path: path.clone() },
        ] {
            let name = format!("{request:?}");
            assert!(matches!(answer(&proxy, request), Some(Err(_))), "{name}");
        }
        assert!(!path.exists());
        proxy.shutdown();
    }

    #[test]
    fn a_notification_of_a_file_that_is_not_open_leaves_the_proxy_running() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("not/there.txt");
        use ProxyNotification::*;
        for notification in [
            OpenFileChanged { path: path.clone() },
            OpenPaths {
                paths: vec![PathObject::from_path(path.clone(), false)],
            },
            LspCancel { id: 1 },
            EditApplied {
                id: 1,
                failure: None,
            },
            Update {
                buffer_id: BufferId::next(),
                path: path.clone(),
                deltas: vec![RopeDelta::simple_edit(
                    floem_rope::Interval::new(0, 0),
                    Rope::from("a"),
                    0,
                )],
                rev: 1,
            },
            SetText {
                buffer_id: BufferId::next(),
                path: path.clone(),
                text: String::new(),
                rev: 1,
            },
            CloseBuffer {
                buffer_id: BufferId::next(),
                path: path.clone(),
            },
        ] {
            let name = format!("{notification:?}");
            let proxy = proxy();
            proxy.notification(notification);
            assert_answers(&proxy, &name);
            proxy.shutdown();
        }
    }

    /// What Lapce is told of `notification`, sent to the proxy with `folder` open.
    fn messages(folder: &Path, notification: ProxyNotification) -> Vec<String> {
        messages_after(folder, |proxy| proxy.handle_notification(notification))
    }

    fn messages_after(
        folder: &Path,
        f: impl FnOnce(&mut Dispatcher),
    ) -> Vec<String> {
        let core_rpc = CoreRpcHandler::new();
        let mut dispatcher =
            Dispatcher::new(core_rpc.clone(), ProxyRpcHandler::new());
        dispatcher.workspace = Some(folder.to_path_buf());
        f(&mut dispatcher);
        core_rpc
            .rx()
            .try_iter()
            .filter_map(|rpc| match rpc {
                CoreRpc::Notification(rpc) => match *rpc {
                    CoreNotification::ShowMessage { title, message } => {
                        Some(format!("{title}: {}", message.message))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    fn assert_told(told: &[String], start: &str, words: &str) {
        assert!(!told.iter().any(|t| t.contains("class=")), "{told:?}");
        assert!(
            matches!(told, [one] if one.starts_with(start) && one.contains(words)),
            "{start:?} .. {words:?} in {told:?}"
        );
    }

    #[test]
    fn a_checkout_that_git_refuses_is_told() {
        let (folder, repo) = repository(&["a.txt"]);
        let base = repo.head().unwrap().peel_to_commit().unwrap();
        let first = repo.head().unwrap().shorthand().unwrap().to_string();
        repo.branch("other", &base, false).unwrap();
        fs::write(folder.path().join("a.txt"), "committed").unwrap();
        commit_all(&repo);
        fs::write(folder.path().join("a.txt"), "mine").unwrap();
        let checkout = |reference: &str| {
            let reference = reference.to_string();
            messages(folder.path(), ProxyNotification::GitCheckout { reference })
        };
        assert_told(
            &checkout("other"),
            "Git Checkout failure: other: ",
            "conflict",
        );
        assert_told(&checkout("none"), "Git Checkout failure: none: ", "none");
        assert_eq!(repo.head().unwrap().shorthand().unwrap(), first);
        let text = fs::read_to_string(folder.path().join("a.txt")).unwrap();
        assert_eq!(text, "mine");

        // One that is no branch, and has no name of its own.
        let commit = repo.head().unwrap().peel_to_commit().unwrap().id();
        assert_eq!(checkout(&commit.to_string()), [""; 0]);
        assert!(repo.head_detached().unwrap());
    }

    #[test]
    fn git_is_told_to_be_missing() {
        let folder = tempfile::tempdir().unwrap();
        let reference = "main".to_string();
        let told =
            messages(folder.path(), ProxyNotification::GitCheckout { reference });
        assert_told(&told, "Git Checkout failure: ", "repository");
    }

    #[test]
    fn an_open_file_outside_the_repository_brings_no_look_at_git() {
        let elsewhere = tempfile::tempdir().unwrap();
        for (what, folder, root, _held) in opened() {
            let looks = |paths: &[PathBuf]| {
                let notifier = FileWatchNotifier::new(
                    Some(folder.clone()),
                    CoreRpcHandler::new(),
                    ProxyRpcHandler::new(),
                    Default::default(),
                );
                let kind = notify::EventKind::Modify(notify::event::ModifyKind::Any);
                let mut event = notify::Event::new(kind);
                event.paths = paths.to_vec();
                notifier.notify(vec![(OPEN_FILE_EVENT_TOKEN, event)]);
                notifier.workspace_fs_change_handler.lock().is_some()
            };
            fs::write(elsewhere.path().join("log"), "").unwrap();
            for name in ["log", "gone"] {
                assert!(!looks(&[elsewhere.path().join(name)]), "{what}: {name}");
            }
            if what == "the root" {
                continue;
            }
            fs::write(root.join("above.txt"), "").unwrap();
            for name in ["above.txt", "gone.txt", "gone/gone.txt"] {
                let path = root.join(name);
                assert!(looks(&[path.canonicalize().unwrap_or(path)]), "{what}");
                assert!(looks(&[root.join(name)]), "{what}: {name}");
            }
        }
    }

    #[test]
    fn the_folders_of_git_are_watched_where_the_workspaces_watch_ends() {
        for (what, folder, root, _held) in opened() {
            let real = |path: PathBuf| path.canonicalize().unwrap();
            let repo = git2::Repository::open(&root).unwrap();
            let watched = git_folders_outside(&folder);
            let is_inside = what == "the root";
            for (path, below) in [
                (repo.path().to_path_buf(), false),
                (repo.commondir().to_path_buf(), false),
                (repo.commondir().join("refs"), true),
                (repo.commondir().join("info"), false),
            ] {
                let is_watched = watched.contains(&(real(path), below));
                assert_eq!(is_watched, !is_inside, "{what}: {watched:?}");
            }
            let root = real(root);
            assert!(watched.iter().all(|(path, _)| *path != root), "{what}");
        }
    }

    /// Whether the looks at git end after a change of HEAD, with Lapce's own watches of `folder`.
    fn at_rest(folder: &Path, seconds: u64) -> bool {
        let core_rpc = CoreRpcHandler::new();
        let last_diff = Arc::new(Mutex::new(DiffInfo::default()));
        let mut watcher = FileWatcher::new();
        watcher.notify(FileWatchNotifier::new(
            Some(folder.to_path_buf()),
            core_rpc.clone(),
            ProxyRpcHandler::new(),
            last_diff.clone(),
        ));
        watch_workspace(&mut watcher, folder);
        let looked_within = |time| {
            let end = std::time::Instant::now() + time;
            while let Ok(rpc) = core_rpc.rx().recv_deadline(end) {
                if let CoreRpc::Notification(rpc) = rpc
                    && matches!(*rpc, CoreNotification::DiffInfo { .. })
                {
                    // It tells only of what is new, so all is made new for the next look.
                    *last_diff.lock() = DiffInfo::default();
                    return true;
                }
            }
            false
        };
        let repo = git2::Repository::discover(folder).unwrap();
        thread::sleep(Duration::from_millis(300));
        fs::write(repo.path().join("HEAD"), "ref: refs/heads/other\n").unwrap();
        assert!(looked_within(Duration::from_secs(20)), "HEAD changed");
        let end = std::time::Instant::now() + Duration::from_secs(seconds);
        while std::time::Instant::now() < end {
            if !looked_within(Duration::from_secs(2)) {
                return true;
            }
        }
        false
    }

    #[test]
    fn a_look_at_git_brings_no_other() {
        for (what, folder, _, _held) in opened() {
            assert!(at_rest(&folder, 20), "{what}: it looks again and again");
        }
    }

    #[test]
    fn only_what_says_something_new_of_git_brings_a_look() {
        use notify::{Event, EventKind, event::*};
        let data = EventKind::Modify(ModifyKind::Any);
        let made = EventKind::Create(CreateKind::Any);
        let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::To));
        for (what, folder, root, _held) in opened() {
            let repo = git2::Repository::open(&root).unwrap();
            let is_inside = what == "the root";
            let token = if is_inside {
                WORKSPACE_EVENT_TOKEN
            } else {
                GIT_EVENT_TOKEN
            };
            let looks = |path: &Path, kind| {
                let notifier = FileWatchNotifier::new(
                    Some(folder.clone()),
                    CoreRpcHandler::new(),
                    ProxyRpcHandler::new(),
                    Default::default(),
                );
                let event = Event::new(kind).add_path(path.to_path_buf());
                notifier.notify(vec![(token, event)]);
                notifier.workspace_fs_change_handler.lock().is_some()
            };
            // The events of the workspace's own watch name the path it was opened by.
            let named = |path: &Path| {
                let path = path.canonicalize().unwrap();
                match path.strip_prefix(root.canonicalize().unwrap()) {
                    Ok(rest) if is_inside => root.join(rest),
                    _ => path,
                }
            };
            let (own, common) = (named(repo.path()), named(repo.commondir()));
            for (git, name) in [
                (&own, "HEAD"),
                (&own, "index"),
                (&own, "MERGE_HEAD"),
                (&own, "rebase-merge/done"),
                (&common, "packed-refs"),
                (&common, "config"),
                (&common, "info/exclude"),
                (&common, "refs/heads/objects/new"),
                (&common, "modules/logs/HEAD"),
            ] {
                assert!(looks(&git.join(name), data), "{what}: {name}");
            }
            assert!(looks(&common.join("refs/heads"), renamed), "{what}");
            for (git, name) in [
                (&common, "objects"),
                (&common, "objects/ab"),
                (&common, "objects/pack/index"),
                (&common, "refs"),
                (&common, "refs/heads"),
                (&common, "logs/refs/heads/main"),
                (&common, "refs/heads/main.lock"),
                (&own, ""),
                (&own, "logs/HEAD"),
                (&own, "index.lock"),
                (&own, "COMMIT_EDITMSG"),
            ] {
                assert!(!looks(&git.join(name), data), "{what}: {name}");
                if !is_inside && !name.starts_with("refs/heads") && !name.is_empty()
                {
                    let is_told = looks(&git.join(name), made);
                    assert_eq!(is_told, name == "refs", "{what}: {name}");
                }
            }
        }
    }

    /// The explorer can show the folder of git.
    #[test]
    fn the_explorer_hears_of_a_new_file_of_git_that_brings_no_look() {
        let (folder, _repo) = repository(&["a.txt"]);
        let core_rpc = CoreRpcHandler::new();
        let notifier = FileWatchNotifier::new(
            Some(folder.path().to_path_buf()),
            core_rpc.clone(),
            ProxyRpcHandler::new(),
            Default::default(),
        );
        let kind = notify::EventKind::Create(notify::event::CreateKind::Any);
        let path = folder.path().join(".git/objects/ab");
        let event = notify::Event::new(kind).add_path(path);
        notifier.notify(vec![(WORKSPACE_EVENT_TOKEN, event)]);
        let mut told = Vec::new();
        while let Ok(CoreRpc::Notification(rpc)) =
            core_rpc.rx().recv_timeout(Duration::from_secs(2))
        {
            told.push(*rpc);
        }
        let is_file_change =
            |rpc: &_| matches!(rpc, CoreNotification::WorkspaceFileChange);
        assert!(
            matches!(&told[..], [rpc] if is_file_change(rpc)),
            "{told:?}"
        );
    }

    #[test]
    fn a_look_at_git_writes_nothing_in_its_folder() {
        struct Heard(mpsc::Sender<notify::Event>);
        impl Notify for Heard {
            fn notify(&self, events: Vec<(WatchToken, notify::Event)>) {
                for (_, event) in events {
                    let _ = self.0.send(event);
                }
            }
        }
        let (folder, repo) = repository(&["a.txt", "b.txt"]);
        // The index holds a time for b.txt that no longer fits, which `git status` writes anew.
        fs::write(folder.path().join("b.txt"), "b.txt").unwrap();
        fs::write(folder.path().join("a.txt"), "changed").unwrap();
        thread::sleep(Duration::from_millis(300));
        let (sender, heard) = mpsc::channel();
        let mut watcher = FileWatcher::new();
        watcher.notify(Heard(sender));
        watcher.watch(repo.path(), true, WatchToken(1));
        // What was written before can be told of late, so not the first look has to be silent.
        let mut told = Vec::new();
        let is_silent = (0..5).any(|look| {
            git_diff_new(folder.path()).unwrap();
            file_get_head(folder.path(), &folder.path().join("a.txt")).unwrap();
            let before = told.len();
            while let Ok(event) = heard.recv_timeout(Duration::from_secs(1)) {
                told.push((look, event));
            }
            told.len() == before
        });
        assert!(is_silent, "each look is told of: {told:#?}");
        fs::write(repo.path().join("written"), "").unwrap();
        assert!(heard.recv_timeout(Duration::from_secs(10)).is_ok());
    }

    /// Each line on which `pattern` is found, with where and what is shown of it.
    fn found_in(
        text: &str,
        pattern: &str,
        whole_word: bool,
        is_regex: bool,
    ) -> Vec<(usize, String)> {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.txt");
        fs::write(&file, text).unwrap();
        let answer = super::search_in_path(
            1,
            &std::sync::atomic::AtomicU64::new(1),
            [file.clone()].into_iter(),
            pattern,
            true,
            whole_word,
            is_regex,
        );
        let Ok(rpc::proxy::ProxyResponse::GlobalSearchResponse { matches }) = answer
        else {
            panic!("{pattern:?}: no answer");
        };
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let found = matches.into_iter().flat_map(|(_, found)| found);
        found
            .map(|found| {
                let line = lines[found.line - 1];
                (found.line, line[found.start..found.end].to_string())
            })
            .collect()
    }

    #[test]
    fn a_match_in_a_long_line_is_told_of_by_its_place_in_what_is_shown() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.txt");
        let (before, after) = ("\u{4e2d}a".repeat(200), " \u{f6}".repeat(200));
        for text in [
            format!("{before}needle{after}"),
            format!("needle{after}"),
            format!("{before}needle"),
            "\u{f6} needle".to_string(),
        ] {
            fs::write(&file, &text).unwrap();
            let answer = super::search_in_path(
                1,
                &std::sync::atomic::AtomicU64::new(1),
                [file.clone()].into_iter(),
                "needle",
                true,
                false,
                false,
            );
            let Ok(rpc::proxy::ProxyResponse::GlobalSearchResponse { matches }) =
                answer
            else {
                panic!("no answer");
            };
            let found = &matches[&file][0];
            assert_eq!(
                found.line_content.get(found.start..found.end),
                Some("needle"),
                "{found:?}"
            );
        }
    }

    #[test]
    fn a_search_of_the_files_ends_with_any_pattern() {
        let long = format!("{}é{}", "中".repeat(90), "文".repeat(90));
        let text = format!("a café b\ncafés\nx中文\n\nfoo\n{long}\nend");
        for whole in [false, true] {
            for pattern in [
                "x*",
                "a|",
                "|a",
                "foo$",
                "^",
                "$",
                "^$",
                "é$",
                "[^a]",
                "\\b",
                "\\s",
                "é",
                "\\W",
                "(?m)$",
                "中*",
                "\\n",
                "(?s).",
                "(?-u:.)",
                "(?-u:\\xc3)",
            ] {
                found_in(&text, pattern, whole, true);
            }
        }
        let found =
            |pattern, whole, is_regex| found_in(&text, pattern, whole, is_regex);
        assert_eq!(found("café", true, false), [(1, "café".to_string())]);
        assert_eq!(found("foo$", false, true), [(5, "foo".to_string())]);
        assert_eq!(found("é", false, false).len(), 3);
    }

    #[test]
    fn a_line_of_a_file_is_searched_without_its_break() {
        for text in ["foo\na foo\n", "foo\r\na foo\r\n"] {
            let found = |pattern| found_in(text, pattern, false, true);
            let both = [1, 2].map(|line| (line, "foo".to_string()));
            assert_eq!(found("foo$"), both, "{text:?}");
            assert_eq!(found("\\s"), [(2, " ".to_string())], "{text:?}");
            assert_eq!(found("[^ao]$"), [], "{text:?}");
        }
    }

    #[test]
    fn a_search_of_the_files_finds_what_each_line_alone_has() {
        let lines = ["", "foo", "a foo;", "\tb ", " ", "café {", "}", "foo"];
        for (end, last) in [("\n", ""), ("\n", "\n"), ("\r\n", ""), ("\r\n", "\r\n")]
        {
            let text = lines.join(end) + last;
            for pattern in [
                "foo",
                "foo$",
                "^foo",
                "^foo$",
                "^$",
                "^",
                "$",
                "x*",
                ";$",
                "\\s",
                "\\s$",
                "^\\s*$",
                "\\s+",
                "\\S$",
                "[^a]$",
                "[^o]",
                "\\W$",
                "\\{\\s*$",
                ".",
                "(?s).$",
                "\\bfoo\\b",
                "\\Bo",
                "\\x{e9}",
                "o|$",
            ] {
                let regex = regex::Regex::new(pattern).unwrap();
                let expected: Vec<_> = (1..)
                    .zip(lines)
                    .filter_map(|(n, line)| {
                        Some((n, regex.find(line)?.as_str().to_string()))
                    })
                    .collect();
                let found = found_in(&text, pattern, false, true);
                assert_eq!(found, expected, "{pattern:?} in {text:?}");
            }
        }
    }
}
