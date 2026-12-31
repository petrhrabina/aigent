use std::{
    collections::HashMap,
    io,
    path::{Component, Path, PathBuf},
    sync::Arc,
    thread,
};

use buffer::{
    Buffer, CannotOpen, OpenFile, OpenFiles, OutOfStep, Saved, disk, get_mod_time,
};
use encoding::rope_text_pos::RopeTextPosition;
use floem_editor_core::buffer::rope_text::RopeTextRef;
use floem_rope::{Rope, RopeDelta};
use fs::{Depth, Quiet, Report, Subscription, Watches};
use lsp_types::{Position, Range, TextDocumentItem, Url};
use plugin_host::{PluginCatalogRpcHandler, catalog::PluginCatalog};
use process::Environment;
use rpc::{
    RequestId, RpcError,
    buffer::BufferId,
    core::{CoreNotification, CoreRpcHandler, FileChanged},
    disk::{DiskStamp, Overwrite},
    proxy::{
        ProxyHandler, ProxyNotification, ProxyRequest, ProxyResponse,
        ProxyRpcHandler,
    },
    style::{LineStyle, SemanticStyles},
};

pub struct Dispatcher {
    workspace: Option<PathBuf>,
    pub proxy_rpc: ProxyRpcHandler,
    core_rpc: CoreRpcHandler,
    catalog_rpc: PluginCatalogRpcHandler,
    buffers: HashMap<PathBuf, Buffer>,
    /// The texts of the buffers for those who read them without the proxy.
    open_files: OpenFiles,
    /// The place of each buffer among them.
    told_texts: HashMap<PathBuf, OpenFile>,
    /// The watches of the open files that are there.
    open_watches: HashMap<PathBuf, Subscription>,
    /// For an open file outside the workspace that is gone, the watch of the folder it is awaited in.
    awaited_in: HashMap<PathBuf, Subscription>,
    /// The watch of the workspace: a file that is open in it can come and go with its folder.
    workspace_watch: Option<Subscription>,
    watches: Watches,
    /// Has the open files looked at whose reports have ended.
    changed_files: Arc<Quiet<PathBuf>>,
    window_id: usize,
    tab_id: usize,
}

impl ProxyHandler for Dispatcher {
    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each message, and all it does is to pass it on"
    )]
    fn handle_notification(&mut self, rpc: ProxyNotification) {
        use ProxyNotification::{
            CloseBuffer, DapContinue, DapDisconnect, DapPause, DapProcessId,
            DapRestart, DapSetBreakpoints, DapStart, DapStepInto, DapStepOut,
            DapStepOver, DapStop, DisableVolt, EditApplied, EnableVolt, Initialize,
            InstallVolt, LspCancel, OpenFileChanged, OpenPaths, ReloadVolt,
            RemoveVolt, RestartServers, SetText, Shutdown, TextComesFrom,
            TookDiskText, Update, UpdatePluginConfigs,
        };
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
                self.workspace_watch = self.workspace.as_ref().and_then(|it| {
                    let changed = self.changed_files.clone();
                    let workspace = it.clone();
                    let heard = move |report| {
                        for path in come_or_gone(report, &workspace) {
                            changed.report(path);
                        }
                    };
                    or_log(it, self.watches.subscribe(it, Depth::All, heard))
                });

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
                self.proxy_rpc.shutdown();
            }
            TookDiskText { path } => {
                if let Some(buffer) = self.buffers.get(&path) {
                    self.catalog_rpc
                        .did_save_text_document(&path, buffer.rope.clone());
                }
            }
            TextComesFrom { path, on_disk } => {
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
                self.tell_text(&path, &text);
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
                self.tell_text(&path, &text);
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
            DapStart {
                config,
                breakpoints,
            } => {
                if let Err(err) = self.catalog_rpc.dap_start(config, breakpoints) {
                    tracing::error!("{:?}", err);
                }
            }
            DapProcessId { dap_id, process_id } => {
                if let Err(err) = self.catalog_rpc.dap_process_id(dap_id, process_id)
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
            RestartServers {} => {
                if let Err(err) = self.catalog_rpc.restart_servers() {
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
            LspCancel { id } => self.catalog_rpc.cancel(id),
            EditApplied { id, failure } => {
                self.catalog_rpc.edit_applied(id, failure.as_deref());
            }
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each message, and all it does is to pass it on"
    )]
    fn handle_request(&mut self, id: RequestId, rpc: ProxyRequest) {
        use ProxyRequest::{
            CallHierarchyIncoming, CheckSave, CodeActionResolve, CompletionResolve,
            DapGetScopes, DapVariable, ExecuteCommand, GetAbilities, GetCodeActions,
            GetCodeLens, GetCodeLensResolve, GetCompletions, GetDefinition,
            GetDocumentFormatting, GetDocumentHighlights, GetDocumentSymbols,
            GetHover, GetInlayHints, GetInlineCompletions, GetOpenFilesContent,
            GetReferences, GetSelectionRange, GetSemanticTokens, GetSignature,
            GetTypeDefinition, GetWorkspaceSymbols, GotoImplementation,
            LspFoldingRange, NewBuffer, PrepareRename, ReadDiskText, Rename,
            ReopenBuffer, Save, ShowCallHierarchy, TakeChanges,
        };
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
                self.catalog_rpc.for_request(id).get_references(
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
                self.catalog_rpc.for_request(id).get_type_definition(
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
                self.catalog_rpc.for_request(id).get_document_symbols(
                    &path,
                    move |_, result| {
                        let result = result
                            .map(|resp| ProxyResponse::GetDocumentSymbols { resp });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetWorkspaceSymbols { path, query } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.for_request(id).get_workspace_symbols(
                    &path,
                    query,
                    move |_, result| {
                        let result = result.map(|symbols| {
                            ProxyResponse::GetWorkspaceSymbols { symbols }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
            }
            GetDocumentFormatting {
                path,
                range,
                options,
            } => {
                let proxy_rpc = self.proxy_rpc.clone();
                self.catalog_rpc.for_request(id).get_document_formatting(
                    &path,
                    range,
                    options,
                    move |_, result| {
                        let result = result.map(|edits| {
                            ProxyResponse::GetDocumentFormatting { edits }
                        });
                        proxy_rpc.handle_response(id, result);
                    },
                );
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
            GetOpenFilesContent {} => {
                let items = self
                    .buffers
                    .iter()
                    .filter_map(|(path, buffer)| {
                        Some(TextDocumentItem {
                            // One without a full path was told to no server when it was opened.
                            uri: Url::from_file_path(path).ok()?,
                            language_id: buffer.language_id.to_string(),
                            version: buffer::version(buffer.rev),
                            text: buffer.get_document(),
                        })
                    })
                    .collect();
                let resp = ProxyResponse::GetOpenFilesContentResponse { items };
                self.proxy_rpc.handle_response(id, Ok(resp));
            }
            Save {
                rev,
                path,
                create_parents,
                autosave,
                over,
            } => {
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
                        code: if err.is::<OutOfStep>() {
                            RpcError::OUT_OF_STEP
                        } else {
                            0
                        },
                        message: err.to_string(),
                    }),
                };
                if is_new && written {
                    self.watch_open_file(&path);
                }
                self.respond_rpc(id, result);
            }
            TakeChanges {} => {
                self.respond_rpc(id, Ok(ProxyResponse::Success {}));
            }
            CheckSave { path, over } => {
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
                self.catalog_rpc.for_request(id).go_to_implementation(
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
    /// # Panics
    ///
    /// Panics when the system does not let files be watched.
    #[must_use]
    pub fn new(
        core_rpc: CoreRpcHandler,
        proxy_rpc: ProxyRpcHandler,
        environment: Environment,
    ) -> Self {
        let plugin_rpc = PluginCatalogRpcHandler::new(core_rpc.clone(), environment);
        let looks = proxy_rpc.clone();
        let changed_files = Quiet::new(move |path| {
            looks.notification(ProxyNotification::OpenFileChanged { path });
        });

        let watches = Watches::new()
            .expect("the system lets the files of a folder be watched");

        Self {
            workspace: None,
            proxy_rpc,
            core_rpc,
            catalog_rpc: plugin_rpc,
            buffers: HashMap::new(),
            open_files: OpenFiles::default(),
            told_texts: HashMap::new(),
            open_watches: HashMap::new(),
            awaited_in: HashMap::new(),
            workspace_watch: None,
            watches,
            changed_files: Arc::new(changed_files),
            window_id: 1,
            tab_id: 1,
        }
    }

    /// Keeps the texts of its open files in `open_files` too.
    #[must_use]
    pub fn with_open_files(self, open_files: OpenFiles) -> Self {
        Self { open_files, ..self }
    }

    /// An open file has this text now, for those who read it without the proxy.
    fn tell_text(&self, path: &Path, text: &Rope) {
        if let Some(told) = self.told_texts.get(path) {
            told.set(text.clone());
        }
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
            buffer::version(buffer.rev),
            buffer.rope.to_string(),
        );
    }

    /// Goes on with `buffer` as the file at its path, in place of one that was there before.
    fn open_buffer(&mut self, buffer: Buffer) {
        let path = buffer.path.clone();
        if let Some(dropped) = self.buffers.remove(&path) {
            let language_id = dropped.language_id.to_string();
            self.catalog_rpc.did_close_document(&path, language_id);
        }
        self.tell_opened(&buffer);
        let told = self.open_files.open(&path, buffer.rope.clone());
        self.told_texts.insert(path.clone(), told);
        self.buffers.insert(path.clone(), buffer);
        self.watch_open_file(&path);
    }

    fn in_workspace(&self, path: &Path) -> bool {
        self.workspace.as_ref().is_some_and(|w| path.starts_with(w))
    }

    /// Watches an open file, or watches it again once it has come or gone. For one that is gone
    /// the nearest folder above it is watched, unless the workspace is, which it is in.
    fn watch_open_file(&mut self, path: &Path) {
        self.unwatch_open_file(path);
        let watch = |path: &Path| {
            let (changed, asked) = (self.changed_files.clone(), path.to_path_buf());
            let heard = move |report| match report {
                Report::Changed(event) => {
                    for path in event.paths {
                        changed.report(path);
                    }
                }
                Report::Missed => changed.report(asked.clone()),
            };
            or_log(path, self.watches.subscribe(path, Depth::Files, heard))
        };
        if path.exists() {
            if let Some(watch) = watch(path) {
                self.open_watches.insert(path.to_path_buf(), watch);
            }
            return;
        }
        if self.in_workspace(path) {
            return;
        }
        if let Some(watch) = folder_to_await_in(path).and_then(watch) {
            self.awaited_in.insert(path.to_path_buf(), watch);
        }
        // It can have come before the folder was watched.
        if path.exists() {
            let path = path.to_path_buf();
            self.proxy_rpc
                .notification(ProxyNotification::OpenFileChanged { path });
        }
    }

    fn unwatch_open_file(&mut self, path: &Path) {
        self.open_watches.remove(path);
        self.awaited_in.remove(path);
    }

    fn respond_rpc(&self, id: RequestId, result: Result<ProxyResponse, RpcError>) {
        self.proxy_rpc.handle_response(id, result);
    }

    /// The buffer of an app's document. A later
    /// opening of the same file has another id, and nothing of the earlier one is for it.
    fn open_buffer_of(&mut self, id: BufferId, path: &Path) -> Option<&mut Buffer> {
        self.buffers.get_mut(path).filter(|it| it.id == id)
    }

    /// Forgets an open file: nobody edits it, and what the servers know of it is what is on disk.
    fn close_buffer(&mut self, path: &Path) {
        let Some(buffer) = self.buffers.remove(path) else {
            return;
        };
        self.told_texts.remove(path);
        self.unwatch_open_file(path);
        self.catalog_rpc
            .did_close_document(path, buffer.language_id.to_string());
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

fn not_open(path: &Path) -> RpcError {
    RpcError {
        code: 0,
        message: format!("{} is not open", path.display()),
    }
}

/// What of the open files can be another after a report of the workspace: only what came, went or has
/// another name, as an open file has its own watch. A folder that is moved says nothing of the files in it.
fn come_or_gone(report: Report, workspace: &Path) -> Vec<PathBuf> {
    use notify::{EventKind, event::ModifyKind};
    match report {
        Report::Changed(event)
            if matches!(
                event.kind,
                EventKind::Create(_)
                    | EventKind::Remove(_)
                    | EventKind::Modify(ModifyKind::Name(_))
            ) =>
        {
            event.paths
        }
        Report::Changed(_) => Vec::new(),
        // Any of them, so all that are open in it are looked at.
        Report::Missed => vec![workspace.to_path_buf()],
    }
}

/// `None` when the path cannot be watched, so its changes are not seen.
fn or_log(path: &Path, watch: io::Result<Subscription>) -> Option<Subscription> {
    match watch {
        Ok(watch) => Some(watch),
        // A file that is not there yet, as a new one before it is saved.
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            tracing::debug!("{path:?} is not watched, it is not there: {err}");
            None
        }
        Err(err) => {
            tracing::warn!(
                "{path:?} could not be watched, its changes are not seen: {err:#}"
            );
            None
        }
    }
}

/// Reads the file at `path`. `None` when there is none, also when it goes just before the read.
fn read_if_there(path: &Path) -> io::Result<Option<disk::OnDisk>> {
    match disk::read(path) {
        Ok(read) => Ok(Some(read)),
        Err(_) if !path.is_file() => Ok(None),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::mpsc, thread, time::Duration};

    use buffer::OpenFiles;
    use floem_rope::{Rope, RopeDelta};
    use lsp_types::{Command, InlineCompletionTriggerKind, Position, Range};
    use process::Environment;
    use rpc::{
        RpcError,
        buffer::BufferId,
        core::{CoreNotification, CoreRpc, CoreRpcHandler},
        disk::Overwrite,
        file::PathObject,
        proxy::{
            ProxyHandler, ProxyNotification, ProxyRequest, ProxyResponse,
            ProxyRpcHandler,
        },
    };

    use super::{Dispatcher, come_or_gone, folder_to_await_in, read_if_there};

    /// Runs a proxy that has no plugin and no workspace.
    fn proxy() -> ProxyRpcHandler {
        let proxy_rpc = ProxyRpcHandler::new();
        let mut dispatcher = Dispatcher::new(
            CoreRpcHandler::new(),
            proxy_rpc.clone(),
            Environment::inherited(),
        );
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
            #[expect(
                clippy::let_underscore_must_use,
                reason = "after the ten seconds nobody waits for the answer"
            )]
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
    #[expect(
        clippy::too_many_lines,
        reason = "it is a table of cases and one loop over them"
    )]
    fn a_request_of_a_file_that_is_not_open_leaves_the_proxy_running() {
        use ProxyRequest::{
            ExecuteCommand, GetAbilities, GetCodeActions, GetCodeLens,
            GetCompletions, GetDefinition, GetDocumentFormatting,
            GetDocumentHighlights, GetDocumentSymbols, GetHover, GetInlayHints,
            GetInlineCompletions, GetReferences, GetSelectionRange,
            GetSemanticTokens, GetSignature, GetTypeDefinition, GetWorkspaceSymbols,
            GotoImplementation, LspFoldingRange, PrepareRename, Rename, Save,
            ShowCallHierarchy,
        };

        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("not/there.txt");
        let position = Position::new(3, 3);
        let p = || path.clone();
        let requests = vec![
            GetHover {
                request_id: 1,
                path: p(),
                position,
            },
            GetSelectionRange {
                path: p(),
                positions: vec![position],
            },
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
            GetWorkspaceSymbols {
                path: p(),
                query: String::new(),
            },
            GetDocumentFormatting {
                path: p(),
                range: None,
                options: lsp_types::FormattingOptions::default(),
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
            GetDocumentHighlights {
                path: p(),
                position,
            },
        ];
        for request in requests {
            let name = format!("{request:?}");
            let proxy = proxy();
            proxy.request_async(request, |_| {});
            assert_answers(&proxy, &name);
            proxy.shutdown();
        }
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
        fs::write(&path, "alpha").unwrap();
        let (core, proxy) = (CoreRpcHandler::new(), ProxyRpcHandler::new());
        let mut dispatcher =
            Dispatcher::new(core.clone(), proxy.clone(), Environment::inherited());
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
    fn the_text_of_an_open_file_is_there_for_all_until_it_is_closed() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        fs::write(&path, "alpha").unwrap();
        let open = OpenFiles::default();
        let mut dispatcher = Dispatcher::new(
            CoreRpcHandler::new(),
            ProxyRpcHandler::new(),
            Environment::inherited(),
        )
        .with_open_files(open.clone());
        let text = || open.text(&path).map(|it| it.to_string());
        let buffer_id = BufferId::next();
        let of = || path.clone();
        dispatcher.handle_request(
            1,
            ProxyRequest::NewBuffer {
                buffer_id,
                path: of(),
            },
        );
        assert_eq!(text().as_deref(), Some("alpha"));
        dispatcher.handle_notification(ProxyNotification::Update {
            buffer_id,
            path: of(),
            deltas: vec![RopeDelta::simple_edit(0..0, Rope::from("1"), 5)],
            rev: 2,
        });
        assert_eq!(text().as_deref(), Some("1alpha"));
        dispatcher.handle_notification(ProxyNotification::SetText {
            buffer_id,
            path: of(),
            text: "beta".into(),
            rev: 3,
        });
        assert_eq!(text().as_deref(), Some("beta"));
        let path = of();
        let close = ProxyNotification::CloseBuffer { buffer_id, path };
        dispatcher.handle_notification(close);
        assert_eq!(text(), None);
    }

    #[test]
    fn a_file_that_cannot_be_read_as_text_is_not_opened() {
        let folder = tempfile::tempdir().unwrap();
        let proxy = proxy();
        fs::write(folder.path().join("a.bin"), [0xff, 0x00]).unwrap();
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
        use ProxyNotification::{
            CloseBuffer, EditApplied, LspCancel, OpenFileChanged, OpenPaths,
            SetText, Update,
        };

        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("not/there.txt");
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
                path,
            },
        ] {
            let name = format!("{notification:?}");
            let proxy = proxy();
            proxy.notification(notification);
            assert_answers(&proxy, &name);
            proxy.shutdown();
        }
    }

    #[test]
    fn all_open_files_are_looked_at_after_changes_that_were_missed() {
        use notify::{Event, EventKind, event::*};
        let (workspace, file) = (Path::new("/a"), Path::new("/a/b.txt"));
        let looked = |report| come_or_gone(report, workspace);
        assert_eq!(looked(fs::Report::Missed), [workspace]);
        let told = |kind| {
            let event = Event::new(kind).add_path(file.to_path_buf());
            looked(fs::Report::Changed(event))
        };
        assert_eq!(told(EventKind::Remove(RemoveKind::File)), [file]);
        let written = EventKind::Modify(ModifyKind::Any);
        assert!(told(written).is_empty(), "it has its own watch");
    }

    /// A report of a change can come from a file that is deleted before it is read.
    #[test]
    fn a_file_that_goes_before_it_is_read_is_no_failure() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.txt");
        fs::write(&file, "alpha").unwrap();
        assert_eq!(read_if_there(&file).unwrap().unwrap().bytes, b"alpha");
        fs::remove_file(&file).unwrap();
        assert!(read_if_there(&file).unwrap().is_none(), "gone");
        fs::create_dir(&file).unwrap();
        assert!(read_if_there(&file).unwrap().is_none(), "a folder now");
    }
}
