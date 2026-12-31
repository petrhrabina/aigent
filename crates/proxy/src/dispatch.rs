use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    thread,
};

use encoding::rope_text_pos::RopeTextPosition;
use floem_editor_core::buffer::rope_text::RopeTextRef;
use floem_rope::Rope;
use lsp_types::{Position, Range};
use plugin_host::{PluginCatalogRpcHandler, catalog::PluginCatalog};
use process::Environment;
use rpc::{
    RequestId, RpcError,
    core::{CoreNotification, CoreRpcHandler},
    proxy::{
        ProxyHandler, ProxyNotification, ProxyRequest, ProxyResponse,
        ProxyRpcHandler,
    },
    style::{LineStyle, SemanticStyles},
};

/// An open file as the servers have been told of it. It goes away once they run without the proxy.
struct Document {
    /// A later opening of the same file has another one, and nothing of the earlier one is for it.
    id: u64,
    text: Rope,
    rev: u64,
}

pub struct Dispatcher {
    workspace: Option<PathBuf>,
    pub proxy_rpc: ProxyRpcHandler,
    core_rpc: CoreRpcHandler,
    catalog_rpc: PluginCatalogRpcHandler,
    documents: HashMap<PathBuf, Document>,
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
            DapContinue, DapDisconnect, DapPause, DapProcessId, DapRestart,
            DapSetBreakpoints, DapStart, DapStepInto, DapStepOut, DapStepOver,
            DapStop, DisableVolt, DocumentChanged, DocumentClosed, DocumentOpened,
            DocumentSaved, EditApplied, EnableVolt, Initialize, InstallVolt,
            LspCancel, OpenPaths, ReloadVolt, RemoveVolt, RestartServers, Shutdown,
            UpdatePluginConfigs,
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
            Shutdown {} => {
                self.catalog_rpc.shutdown();
                self.proxy_rpc.shutdown();
            }
            DocumentOpened {
                id,
                path,
                text,
                rev,
            } => self.open_document(path, Document { id, text, rev }),
            DocumentChanged {
                id,
                path,
                deltas,
                text,
                rev,
            } => {
                let Some(document) = self.document_of(id, &path) else {
                    return;
                };
                document.rev = rev;
                let before = std::mem::replace(&mut document.text, text.clone());
                self.catalog_rpc
                    .did_change_text_document(&path, rev, deltas, before, text);
            }
            DocumentSaved { id, path } => {
                if let Some(document) = self.document_of(id, &path) {
                    let text = document.text.clone();
                    self.catalog_rpc.did_save_text_document(&path, text);
                }
            }
            DocumentClosed { id, path } => {
                if self.document_of(id, &path).is_some() {
                    self.close_document(&path);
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
            CallHierarchyIncoming, CodeActionResolve, CompletionResolve,
            DapGetScopes, DapVariable, ExecuteCommand, GetAbilities, GetCodeActions,
            GetCodeLens, GetCodeLensResolve, GetCompletions, GetDefinition,
            GetDocumentFormatting, GetDocumentHighlights, GetDocumentSymbols,
            GetHover, GetInlayHints, GetInlineCompletions, GetReferences,
            GetSelectionRange, GetSemanticTokens, GetSignature, GetTypeDefinition,
            GetWorkspaceSymbols, GotoImplementation, LspFoldingRange, PrepareRename,
            Rename, ShowCallHierarchy,
        };
        match rpc {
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
                let Some(document) = self.documents.get(&path) else {
                    return self.respond_rpc(id, Err(not_open(&path)));
                };
                let range = Range {
                    start: Position::new(0, 0),
                    end: RopeTextRef::new(&document.text)
                        .offset_to_position(document.text.len()),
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
                let Some(document) = self.documents.get(&path) else {
                    return self.respond_rpc(id, Err(not_open(&path)));
                };
                let text = document.text.clone();
                let rev = document.rev;
                let len = text.len();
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
    #[must_use]
    pub fn new(
        core_rpc: CoreRpcHandler,
        proxy_rpc: ProxyRpcHandler,
        environment: Environment,
    ) -> Self {
        let catalog_rpc =
            PluginCatalogRpcHandler::new(core_rpc.clone(), environment);
        Self {
            workspace: None,
            proxy_rpc,
            core_rpc,
            catalog_rpc,
            documents: HashMap::new(),
            window_id: 1,
            tab_id: 1,
        }
    }

    /// Goes on with `document` as the file at the path, in place of one that was there before.
    fn open_document(&mut self, path: PathBuf, document: Document) {
        self.close_document(&path);
        self.catalog_rpc.did_open_document(
            &path,
            language_of(&path),
            buffer::version(document.rev),
            document.text.to_string(),
        );
        self.documents.insert(path, document);
    }

    fn document_of(&mut self, id: u64, path: &Path) -> Option<&mut Document> {
        self.documents.get_mut(path).filter(|it| it.id == id)
    }

    fn close_document(&mut self, path: &Path) {
        if self.documents.remove(path).is_some() {
            self.catalog_rpc.did_close_document(path, language_of(path));
        }
    }

    fn respond_rpc(&self, id: RequestId, result: Result<ProxyResponse, RpcError>) {
        self.proxy_rpc.handle_response(id, result);
    }
}

fn language_of(path: &Path) -> String {
    buffer::language_id_from_path(path)
        .unwrap_or_default()
        .to_string()
}

fn not_open(path: &Path) -> RpcError {
    RpcError {
        code: 0,
        message: format!("{} is not open", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, sync::mpsc, thread, time::Duration};

    use floem_rope::{Rope, RopeDelta};
    use lsp_types::{Command, InlineCompletionTriggerKind, Position, Range};
    use process::Environment;
    use rpc::{
        RpcError,
        core::CoreRpcHandler,
        file::PathObject,
        proxy::{
            ProxyHandler, ProxyNotification, ProxyRequest, ProxyResponse,
            ProxyRpcHandler,
        },
    };

    use super::Dispatcher;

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
        let path = PathBuf::from("/not/open.txt");
        let answer = answer(proxy, ProxyRequest::GetInlayHints { path });
        assert!(
            matches!(answer, Some(Err(_))),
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
            GotoImplementation, LspFoldingRange, PrepareRename, Rename,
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

    #[test]
    fn a_file_that_is_opened_again_is_on_its_own() {
        let mut dispatcher = Dispatcher::new(
            CoreRpcHandler::new(),
            ProxyRpcHandler::new(),
            Environment::inherited(),
        );
        let path = || PathBuf::from("/a.txt");
        let edit = |id, text: &str| ProxyNotification::DocumentChanged {
            id,
            path: path(),
            deltas: vec![RopeDelta::simple_edit(0..0, Rope::from("1"), 5)],
            text: text.into(),
            rev: 2,
        };
        let mut told = |notification| {
            dispatcher.handle_notification(notification);
            let open = dispatcher.documents.get(&path());
            open.map(|it| (it.rev, it.text.to_string()))
        };
        let open = |id| ProxyNotification::DocumentOpened {
            id,
            path: path(),
            text: "alpha".into(),
            rev: 1,
        };
        let close = |id| ProxyNotification::DocumentClosed { id, path: path() };
        let has = |rev, text: &str| Some((rev, text.to_string()));
        assert_eq!(told(open(1)), has(1, "alpha"));
        assert_eq!(told(edit(1, "1alpha")), has(2, "1alpha"));
        assert_eq!(told(open(2)), has(1, "alpha"));
        // What was still on its way from the first one.
        assert_eq!(told(edit(1, "1alpha")), has(1, "alpha"));
        assert_eq!(told(close(1)), has(1, "alpha"));
        assert_eq!(told(close(2)), None);
    }

    #[test]
    fn a_question_that_needs_the_text_of_a_file_that_is_not_open_is_an_error() {
        let path = PathBuf::from("/not/open.txt");
        let proxy = proxy();
        for request in [
            ProxyRequest::GetInlayHints { path: path.clone() },
            ProxyRequest::GetSemanticTokens { path },
        ] {
            let name = format!("{request:?}");
            assert!(matches!(answer(&proxy, request), Some(Err(_))), "{name}");
        }
        proxy.shutdown();
    }

    #[test]
    fn a_notification_of_a_file_that_is_not_open_leaves_the_proxy_running() {
        use ProxyNotification::{
            DocumentChanged, DocumentClosed, DocumentSaved, EditApplied, LspCancel,
            OpenPaths,
        };

        let path = PathBuf::from("/not/there.txt");
        for notification in [
            OpenPaths {
                paths: vec![PathObject::from_path(path.clone(), false)],
            },
            LspCancel { id: 1 },
            EditApplied {
                id: 1,
                failure: None,
            },
            DocumentChanged {
                id: 1,
                path: path.clone(),
                deltas: vec![RopeDelta::simple_edit(0..0, Rope::from("a"), 0)],
                text: "a".into(),
                rev: 1,
            },
            DocumentSaved {
                id: 1,
                path: path.clone(),
            },
            DocumentClosed { id: 1, path },
        ] {
            let name = format!("{notification:?}");
            let proxy = proxy();
            proxy.notification(notification);
            assert_answers(&proxy, &name);
            proxy.shutdown();
        }
    }
}
