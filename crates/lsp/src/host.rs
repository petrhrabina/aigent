//! What the application does for a plugin or a language server: what of the protocol it wants to hear, and
//! the answers to what it asks.

use std::{
    borrow::Cow,
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Result, anyhow};
use crossbeam_channel::{Receiver, Sender};
use encoding::{byte_at, utf16_at};
use floem_rope::Rope;
use jsonrpc_lite::{Id, Params};
use lsp_types::{
    ApplyWorkspaceEditParams, CodeActionProviderCapability,
    DidChangeTextDocumentParams, DidSaveTextDocumentParams, DocumentSelector,
    FoldingRangeProviderCapability, HoverProviderCapability,
    ImplementationProviderCapability, LogMessageParams, MessageType, OneOf,
    ProgressParams, PublishDiagnosticsParams, Registration, RegistrationParams,
    SemanticTokens, SemanticTokensLegend, SemanticTokensServerCapabilities,
    ServerCapabilities, ShowMessageParams, TextDocumentIdentifier,
    TextDocumentSaveRegistrationOptions, TextDocumentSyncCapability,
    TextDocumentSyncKind, TextDocumentSyncSaveOptions,
    TypeDefinitionProviderCapability,
    notification::{
        Cancel, DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument,
        DidSaveTextDocument, Initialized, LogMessage, Notification, Progress,
        PublishDiagnostics, ShowMessage,
    },
    request::{
        ApplyWorkspaceEdit, CallHierarchyIncomingCalls, CallHierarchyPrepare,
        CodeActionRequest, CodeActionResolveRequest, CodeLensRequest,
        CodeLensResolve, Completion, DocumentHighlightRequest,
        DocumentSymbolRequest, ExecuteCommand, FoldingRangeRequest, Formatting,
        GotoDefinition, GotoImplementation, GotoTypeDefinition, HoverRequest,
        Initialize, InlayHintRefreshRequest, InlayHintRequest,
        InlineCompletionRequest, PrepareRenameRequest, RangeFormatting, References,
        RegisterCapability, Rename, ResolveCompletionItem, SelectionRangeRequest,
        SemanticTokensFullRequest, SemanticTokensRefresh, SignatureHelpRequest,
        WorkDoneProgressCreate, WorkspaceSymbolRequest,
    },
};
use psp_types::{
    ExecuteProcess, ExecuteProcessParams, ExecuteProcessResult,
    RegisterDebuggerType, Request, SendLspNotification, SendLspNotificationParams,
    SendLspRequest, SendLspRequestParams, SendLspRequestResult, StartLspServer,
    StartLspServerParams, StartLspServerResult,
};

use crate::{
    abilities::abilities,
    answers::Coloured,
    document_change::DocumentChange,
    filter::{DocumentFilter, is_for},
    ids::{PluginId, VoltID},
    psp::{PluginServerRpcHandler, ResponseSender, RpcCallback, without_message},
    refusal::RpcError,
    requests::{ServerToStart, ServersRpc},
    said::{LogLevel, Sayer},
};
struct SaveRegistration {
    include_text: bool,
    /// `None` for the files that the server serves.
    filters: Option<Vec<DocumentFilter>>,
}

#[derive(Default)]
struct ServerRegistrations {
    save: Option<SaveRegistration>,
}

/// The answer to a request of a plugin or server that Lapce has no handler for.
const REQUEST_NOT_SUPPORTED: &str = "request not supported";

pub struct PluginHostHandler {
    volt_id: VoltID,
    volt_display_name: String,
    pwd: Option<PathBuf>,
    pub workspace: Option<PathBuf>,
    document_selector: Arc<Vec<DocumentFilter>>,
    sayer: Sayer,
    pub catalog_rpc: ServersRpc,
    pub server_rpc: PluginServerRpcHandler,
    pub server_capabilities: ServerCapabilities,
    server_registrations: ServerRegistrations,

    /// Language servers that this plugin has spawned.\
    /// Note that these plugin ids could be 'dead' if the LSP died/exited.  
    spawned_lsp: HashMap<PluginId, SpawnedLspInfo>,
    /// Nothing is sent. The receiver's end tells the servers on their way to start that this
    /// handler is gone.
    ended: (Sender<()>, Receiver<()>),
}

impl PluginHostHandler {
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    pub fn new(
        workspace: Option<PathBuf>,
        pwd: Option<PathBuf>,
        volt_id: VoltID,
        volt_display_name: String,
        document_selector: &DocumentSelector,
        sayer: Sayer,
        server_rpc: PluginServerRpcHandler,
        catalog_rpc: ServersRpc,
    ) -> Self {
        let document_selector = document_selector
            .iter()
            .map(DocumentFilter::from_lsp_filter_loose)
            .collect();
        Self {
            pwd,
            workspace,
            volt_id,
            volt_display_name,
            document_selector: Arc::new(document_selector),
            sayer,
            catalog_rpc,
            server_rpc,
            server_capabilities: ServerCapabilities::default(),
            server_registrations: ServerRegistrations::default(),
            spawned_lsp: HashMap::new(),
            ended: crossbeam_channel::bounded(0),
        }
    }

    #[must_use]
    pub fn document_supported(
        &self,
        language_id: Option<&str>,
        path: Option<&Path>,
    ) -> bool {
        is_for(&self.document_selector, language_id, path)
    }

    /// Lets the app know what the server of this handler can be asked for.
    pub(crate) fn tell_abilities(&mut self) {
        let capabilities = self.server_capabilities.clone();
        let abilities =
            abilities(&capabilities, |method| self.method_registered(method));
        self.server_rpc
            .set_serves(self.document_selector.clone(), abilities);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each method of the protocol"
    )]
    pub fn method_registered(&mut self, method: &str) -> bool {
        match method {
            Initialize::METHOD | Initialized::METHOD => true,
            // `rust-analyzer` denies it and does it: only there an import comes from. Which items are
            // worth the question is up to who asks.
            Completion::METHOD | ResolveCompletionItem::METHOD => {
                self.server_capabilities.completion_provider.is_some()
            }
            DidOpenTextDocument::METHOD | DidCloseTextDocument::METHOD => {
                match &self.server_capabilities.text_document_sync {
                    Some(TextDocumentSyncCapability::Kind(kind)) => {
                        kind != &TextDocumentSyncKind::NONE
                    }
                    Some(TextDocumentSyncCapability::Options(options)) => options
                        .open_close
                        .or_else(|| {
                            options
                                .change
                                .map(|kind| kind != TextDocumentSyncKind::NONE)
                        })
                        .unwrap_or(false),
                    None => false,
                }
            }
            DidChangeTextDocument::METHOD => {
                match &self.server_capabilities.text_document_sync {
                    Some(TextDocumentSyncCapability::Kind(kind)) => {
                        kind != &TextDocumentSyncKind::NONE
                    }
                    Some(TextDocumentSyncCapability::Options(options)) => options
                        .change
                        .is_some_and(|kind| kind != TextDocumentSyncKind::NONE),
                    None => false,
                }
            }
            SignatureHelpRequest::METHOD => {
                self.server_capabilities.signature_help_provider.is_some()
            }
            HoverRequest::METHOD => self
                .server_capabilities
                .hover_provider
                .as_ref()
                .is_some_and(|c| match c {
                    HoverProviderCapability::Simple(is_capable) => *is_capable,
                    HoverProviderCapability::Options(_) => true,
                }),
            GotoDefinition::METHOD => self
                .server_capabilities
                .definition_provider
                .as_ref()
                .is_some_and(|d| match d {
                    OneOf::Left(is_capable) => *is_capable,
                    OneOf::Right(_) => true,
                }),
            GotoTypeDefinition::METHOD => {
                match &self.server_capabilities.type_definition_provider {
                    Some(TypeDefinitionProviderCapability::Simple(is_capable)) => {
                        *is_capable
                    }
                    Some(TypeDefinitionProviderCapability::Options(_)) => true,
                    None => false,
                }
            }
            References::METHOD => {
                is_on(self.server_capabilities.references_provider.as_ref())
            }
            GotoImplementation::METHOD => {
                match &self.server_capabilities.implementation_provider {
                    Some(ImplementationProviderCapability::Simple(is_capable)) => {
                        *is_capable
                    }
                    Some(ImplementationProviderCapability::Options(_)) => true,
                    None => false,
                }
            }
            FoldingRangeRequest::METHOD => self
                .server_capabilities
                .folding_range_provider
                .as_ref()
                .is_some_and(|r| match r {
                    FoldingRangeProviderCapability::Simple(support) => *support,
                    FoldingRangeProviderCapability::FoldingProvider(_)
                    | FoldingRangeProviderCapability::Options(_) => {
                        // todo
                        true
                    }
                }),
            CodeActionRequest::METHOD => self
                .server_capabilities
                .code_action_provider
                .as_ref()
                .is_some_and(|a| match a {
                    CodeActionProviderCapability::Simple(is_capable) => *is_capable,
                    CodeActionProviderCapability::Options(_) => true,
                }),
            Formatting::METHOD => is_on(
                self.server_capabilities
                    .document_formatting_provider
                    .as_ref(),
            ),
            RangeFormatting::METHOD => is_on(
                self.server_capabilities
                    .document_range_formatting_provider
                    .as_ref(),
            ),
            SemanticTokensFullRequest::METHOD => {
                self.server_capabilities.semantic_tokens_provider.is_some()
            }
            InlayHintRequest::METHOD => {
                is_on(self.server_capabilities.inlay_hint_provider.as_ref())
            }
            InlineCompletionRequest::METHOD => self
                .server_capabilities
                .inline_completion_provider
                .is_some(),
            DocumentSymbolRequest::METHOD => {
                is_on(self.server_capabilities.document_symbol_provider.as_ref())
            }
            WorkspaceSymbolRequest::METHOD => {
                is_on(self.server_capabilities.workspace_symbol_provider.as_ref())
            }
            PrepareRenameRequest::METHOD | Rename::METHOD => {
                is_on(self.server_capabilities.rename_provider.as_ref())
            }
            ExecuteCommand::METHOD => {
                self.server_capabilities.execute_command_provider.is_some()
            }
            SelectionRangeRequest::METHOD => {
                self.server_capabilities.selection_range_provider.is_some()
            }
            CodeActionResolveRequest::METHOD => {
                self.server_capabilities.code_action_provider.is_some()
            }
            CodeLensRequest::METHOD => {
                self.server_capabilities.code_lens_provider.is_some()
            }
            CodeLensResolve::METHOD => self
                .server_capabilities
                .code_lens_provider
                .as_ref()
                .and_then(|x| x.resolve_provider)
                .unwrap_or(false),
            CallHierarchyPrepare::METHOD | CallHierarchyIncomingCalls::METHOD => {
                self.server_capabilities.call_hierarchy_provider.is_some()
            }
            DocumentHighlightRequest::METHOD => is_on(
                self.server_capabilities
                    .document_highlight_provider
                    .as_ref(),
            ),
            _ => false,
        }
    }

    fn check_save_capability(&self, language_id: &str, path: &Path) -> (bool, bool) {
        let is_served = self.document_supported(Some(language_id), Some(path));
        if is_served {
            let (should_send, include_text) = self
                .server_capabilities
                .text_document_sync
                .as_ref()
                .and_then(|sync| match sync {
                    TextDocumentSyncCapability::Kind(_) => None,
                    TextDocumentSyncCapability::Options(options) => Some(options),
                })
                .and_then(|o| o.save.as_ref())
                .map_or((false, false), |o| match o {
                    TextDocumentSyncSaveOptions::Supported(is_supported) => {
                        (*is_supported, true)
                    }
                    TextDocumentSyncSaveOptions::SaveOptions(options) => {
                        (true, options.include_text.unwrap_or(false))
                    }
                });
            if should_send {
                return (true, include_text);
            }
        }

        if let Some(options) = self.server_registrations.save.as_ref() {
            let Some(filters) = &options.filters else {
                return (is_served, options.include_text && is_served);
            };
            for filter in filters {
                if (filter.language_id.is_none()
                    || filter.language_id.as_deref() == Some(language_id))
                    && filter.pattern.as_ref().is_none_or(|it| it.is_match(path))
                {
                    return (true, options.include_text);
                }
            }
        }

        (false, false)
    }

    fn register_capabilities(&mut self, registrations: Vec<Registration>) {
        for registration in registrations {
            let method = registration.method.clone();
            if let Err(err) = self.register_capability(registration) {
                tracing::warn!(
                    "{} registered the capability {method} in a way Aigent does \
                     not understand, it is ignored: {err:#}",
                    self.volt_id
                );
            }
        }
    }

    fn register_capability(&mut self, registration: Registration) -> Result<()> {
        match registration.method.as_str() {
            DidSaveTextDocument::METHOD => {
                let options = registration
                    .register_options
                    .ok_or_else(|| anyhow!("don't have options"))?;
                let options: TextDocumentSaveRegistrationOptions =
                    serde_json::from_value(options)?;
                self.server_registrations.save = Some(SaveRegistration {
                    include_text: options.include_text.unwrap_or(false),
                    filters: options
                        .text_document_registration_options
                        .document_selector
                        .map(|s| {
                            s.iter()
                                .map(DocumentFilter::from_lsp_filter_loose)
                                .collect()
                        }),
                });
            }
            _ => {
                // Servers register whatever they can do: most of it Lapce asks for
                // by the static capabilities, so this is no failure.
                tracing::debug!(
                    "{} registered the capability {}, which Aigent does not handle",
                    self.volt_id,
                    registration.method
                );
            }
        }
        Ok(())
    }

    pub fn handle_request(
        &mut self,
        id: Id,
        method: &str,
        params: Params,
        resp: &ResponseSender,
    ) {
        if method == ApplyWorkspaceEdit::METHOD {
            // `resp` goes away without an answer: that one comes from the user's window, and the
            // thread that reads what the server says must not wait for it.
            return self.apply_edit(id, params, resp);
        }
        if let Err(err) = self.process_request(method, params, resp.clone()) {
            if err.to_string() == REQUEST_NOT_SUPPORTED {
                // Servers ask for what a client may refuse: the error answers them.
                tracing::debug!(
                    "{} made the request {method}, which Aigent does not support",
                    self.volt_id
                );
            } else {
                tracing::warn!(
                    "the request {method} of {} failed: {err:#}",
                    self.volt_id
                );
            }
            resp.send_err(0, err.to_string());
        }
    }

    fn apply_edit(&self, id: Id, params: Params, resp: &ResponseSender) {
        let params = serde_json::to_value(params)
            .and_then(serde_json::from_value::<ApplyWorkspaceEditParams>);
        match params {
            Ok(params) => {
                let server = self.server_rpc.clone();
                self.catalog_rpc.ask_for_edit(server, id, params.edit);
            }
            Err(err) => {
                tracing::warn!(
                    "{} asked for an edit that is not understood: {err:#}",
                    self.volt_id
                );
                resp.send_err(0, err.to_string());
            }
        }
    }

    pub(crate) fn process_request(
        &mut self,
        method: &str,
        params: Params,
        resp: ResponseSender,
    ) -> Result<()> {
        match method {
            WorkDoneProgressCreate::METHOD => {
                resp.send_null();
            }
            SemanticTokensRefresh::METHOD | InlayHintRefreshRequest::METHOD => {
                resp.send_null();
                self.sayer.ask_servers_again();
            }
            RegisterCapability::METHOD => {
                let params: RegistrationParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                self.register_capabilities(params.registrations);
                resp.send_null();
            }
            ExecuteProcess::METHOD => {
                let params: ExecuteProcessParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                let output = self
                    .catalog_rpc
                    .environment
                    .command(params.program)
                    .args(params.args)
                    .output()?;

                resp.send(ExecuteProcessResult {
                    success: output.status.success(),
                    stdout: Some(output.stdout),
                    stderr: Some(output.stderr),
                });
            }
            // Aigent has no debugger. A plugin that gives a language server too must not end on that.
            RegisterDebuggerType::METHOD => resp.send_null(),
            StartLspServer::METHOD => {
                let params: StartLspServerParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                self.start_server(params, Some(resp));
            }
            SendLspNotification::METHOD => {
                let params: SendLspNotificationParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                let lsp_id = params.id;
                let method = params.method;
                let params = params.params;

                // The lsp ids we give the plugins are just the plugin id of the lsp
                let plugin_id = PluginId(lsp_id);

                if !self.spawned_lsp.contains_key(&plugin_id) {
                    return Err(anyhow!("lsp not found, it may have exited"));
                }

                // Send the notification to the plugin
                self.catalog_rpc.send_notification(
                    Some(plugin_id),
                    method,
                    params,
                    None,
                    None,
                    false,
                );
            }
            SendLspRequest::METHOD => {
                let params: SendLspRequestParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                let lsp_id = params.id;
                let method = params.method;
                let params = params.params;

                // The lsp ids we give the plugins are just the plugin id of the lsp
                let plugin_id = PluginId(lsp_id);

                if !self.spawned_lsp.contains_key(&plugin_id) {
                    return Err(anyhow!("lsp not found, it may have exited"));
                }

                // Send the request to the plugin
                self.catalog_rpc.send_request(
                    Some(plugin_id),
                    None,
                    method,
                    params,
                    None,
                    None,
                    false,
                    move |_, res| {
                        // We just directly send it back to the plugin that requested this
                        match res {
                            Ok(res) => {
                                resp.send(SendLspRequestResult { result: res });
                            }
                            Err(err) => {
                                resp.send_err(err.code, err.message);
                            }
                        }
                    },
                );
            }
            _ => return Err(anyhow!(REQUEST_NOT_SUPPORTED)),
        }

        Ok(())
    }

    /// Does what the plugin or the server says by the notification.
    ///
    /// # Errors
    ///
    /// Fails when the parameters are not those of the method.
    pub fn handle_notification(
        &mut self,
        method: &str,
        params: Params,
        from: String,
    ) -> Result<()> {
        match method {
            // TODO: remove this after the next release and once we convert all the existing plugins to use the request.
            StartLspServer::METHOD => {
                self.sayer.log(
                    LogLevel::Warn,
                    format!(
                        "[{}] Usage of startLspServer as a notification is deprecated.",
                        self.volt_display_name
                    ),
                    Some(format!("lsp::psp::{}::{}::StartLspServer", self.volt_id.author, self.volt_id.name)),
                );

                let params: StartLspServerParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                self.start_server(params, None);
            }
            PublishDiagnostics::METHOD => {
                let diagnostics: PublishDiagnosticsParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                let plugin_id = self.server_rpc.plugin_id;
                self.catalog_rpc
                    .given
                    .lock()
                    .publish(plugin_id, diagnostics);
            }
            Progress::METHOD => {
                let progress: ProgressParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                let plugin_id = self.server_rpc.plugin_id;
                self.catalog_rpc.given.lock().progress(plugin_id, progress);
            }
            ShowMessage::METHOD => {
                let message: ShowMessageParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                let title = format!("Plugin: {}", self.volt_display_name);
                self.catalog_rpc.sayer.show_message(title, message);
            }
            LogMessage::METHOD => {
                let mut message: LogMessageParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                message.message = without_message(&message.message).into_owned();
                self.catalog_rpc.sayer.log_message(
                    message,
                    format!(
                        "lsp::psp::{}::{}::LogMessage",
                        self.volt_id.author, self.volt_id.name
                    ),
                );
            }
            Cancel::METHOD => {
                // Nothing that a server asks for here takes so long that it could be given up.
            }
            "experimental/serverStatus" => {
                let param: ServerStatusParams =
                    serde_json::from_value(serde_json::to_value(params)?)?;
                if !param.is_ok()
                    && let Some(msg) = &param.message
                {
                    self.sayer.show_message(
                        from,
                        ShowMessageParams {
                            typ: if param.is_warning() {
                                MessageType::WARNING
                            } else {
                                MessageType::ERROR
                            },
                            message: msg.clone(),
                        },
                    );
                }
            }
            _ => {
                self.sayer.log(
                    LogLevel::Warn,
                    format!("host notification {method} not handled"),
                    Some(format!(
                        "lsp::psp::{}::{}::{method}",
                        self.volt_id.author, self.volt_id.name
                    )),
                );
            }
        }
        Ok(())
    }

    pub fn handle_did_save_text_document(
        &self,
        language_id: String,
        path: PathBuf,
        text_document: TextDocumentIdentifier,
        text: &Rope,
    ) {
        let (should_send, include_text) =
            self.check_save_capability(language_id.as_str(), &path);
        if !should_send {
            return;
        }
        let params = DidSaveTextDocumentParams {
            text_document,
            text: if include_text {
                Some(text.to_string())
            } else {
                None
            },
        };
        self.server_rpc.server_notification(
            DidSaveTextDocument::METHOD,
            params,
            Some(language_id),
            Some(path),
            false,
        );
    }

    pub fn handle_did_change_text_document(&mut self, change: &DocumentChange) {
        let path = change.document.uri.to_file_path().ok();
        let language_id = &change.language_id;
        if !self.document_supported(Some(language_id), path.as_deref()) {
            return;
        }

        let kind = match &self.server_capabilities.text_document_sync {
            Some(TextDocumentSyncCapability::Kind(kind)) => *kind,
            Some(TextDocumentSyncCapability::Options(options)) => {
                options.change.unwrap_or(TextDocumentSyncKind::NONE)
            }
            None => TextDocumentSyncKind::NONE,
        };
        let content_changes = match kind {
            TextDocumentSyncKind::FULL => change.whole(),
            TextDocumentSyncKind::INCREMENTAL => change.parts(),
            _ => return,
        };
        let params = DidChangeTextDocumentParams {
            text_document: change.document.clone(),
            content_changes,
        };
        self.server_rpc.server_notification(
            DidChangeTextDocument::METHOD,
            params,
            Some(language_id.clone()),
            path,
            false,
        );
    }

    pub fn format_semantic_tokens(
        &self,
        tokens: &SemanticTokens,
        text: &Rope,
        f: Box<dyn RpcCallback<Vec<Coloured>, RpcError>>,
    ) {
        let result = format_semantic_styles(
            text,
            self.server_capabilities.semantic_tokens_provider.as_ref(),
            tokens,
        )
        .ok_or_else(|| RpcError {
            code: 0,
            message: "can't get styles".to_string(),
        });
        f.call(result);
    }

    /// Starts a server for the plugin, and answers `resp` once it has started or could not.
    fn start_server(
        &mut self,
        params: StartLspServerParams,
        resp: Option<ResponseSender>,
    ) {
        let uri = &params.server_uri;
        let program = match uri.scheme() {
            "file" => uri.to_file_path().ok().map(|p| p.display().to_string()),
            "urn" => Some(uri.path().to_string()),
            _ => None,
        };
        let program = program.unwrap_or_else(|| uri.to_string());
        let plugin_id = PluginId::next();
        self.spawned_lsp
            .insert(plugin_id, SpawnedLspInfo { program, resp });
        let workspace = self.workspace.clone();
        let pwd = self.pwd.clone();
        let catalog_rpc = self.catalog_rpc.clone();
        let volt_id = self.volt_id.clone();
        let volt_display_name = self.volt_display_name.clone();
        let spawner = self.server_rpc.clone();
        let spawner_ended = self.ended.1.clone();
        let server = ServerToStart {
            params,
            workspace,
            volt_id,
            volt_display_name,
            spawner,
            plugin_id,
            pwd,
            spawner_ended,
        };
        if let Err(err) = catalog_rpc.start_server(server) {
            // The folder has ended, and so will the plugin, which gets no answer.
            tracing::debug!("a language server is not started: {err:#}");
            self.spawned_lsp.remove(&plugin_id);
        }
    }

    pub fn handle_spawned_plugin_loaded(&mut self, plugin_id: PluginId) {
        let info = self.spawned_lsp.get_mut(&plugin_id);
        if let Some(resp) = info.and_then(|info| info.resp.take()) {
            resp.send(StartLspServerResult { id: plugin_id.0 });
        }
    }

    pub fn handle_spawned_plugin_failed(&mut self, plugin_id: PluginId, why: &str) {
        let Some(info) = self.spawned_lsp.remove(&plugin_id) else {
            return;
        };
        let message = format!("{} could not be started: {why}", info.program);
        let title = format!("Plugin: {}", self.volt_display_name);
        self.sayer.show_error(&title, message.clone());
        self.catalog_rpc
            .plugin_failed(self.volt_id.clone(), message.clone());
        if let Some(resp) = info.resp {
            resp.send_err(0, message);
        }
    }

    /// The plugin has said what it can do. One that can do something is a server itself, and runs again after
    /// a failure.
    pub fn handle_initialized(&mut self, capabilities: ServerCapabilities) {
        if capabilities != ServerCapabilities::default() {
            self.catalog_rpc.plugin_serves(self.volt_id.clone());
        }
        self.server_capabilities = capabilities;
    }

    /// The plugin has ended by itself. The servers that it has started go on without it, so it has failed only
    /// when there are none.
    pub fn handle_stopped(&self, why: &str) {
        if self.spawned_lsp.is_empty() {
            let why = format!("It has stopped: {why}");
            self.catalog_rpc.plugin_failed(self.volt_id.clone(), why);
        }
    }
}

/// How a server is, as `rust-analyzer` says it.
#[derive(serde::Deserialize)]
struct ServerStatusParams {
    health: String,
    message: Option<String>,
}

impl ServerStatusParams {
    fn is_ok(&self) -> bool {
        self.health.as_str() == "ok"
    }

    fn is_warning(&self) -> bool {
        self.health.as_str() == "warning"
    }
}

/// Information that a plugin associates with a spawned language server.
struct SpawnedLspInfo {
    program: String,
    /// The response sender to use when the lsp is initialized, if the plugin waits for it.
    resp: Option<ResponseSender>,
}

/// A line of a text in which places of UTF-16 are looked for from the start to the end. It goes on from the
/// last one: a minified line has a great many of them.
struct LineWalk<'a> {
    /// Without its break.
    line: Cow<'a, str>,
    /// Where it starts in the whole text.
    start: usize,
    /// The last place, in the line.
    byte: usize,
    utf16: usize,
}

impl<'a> LineWalk<'a> {
    /// `None` when the text has no such line.
    fn of(text: &'a Rope, number: usize) -> Option<Self> {
        let last = text.line_of_offset(text.len());
        if number > last {
            return None;
        }
        let start = text.offset_of_line(number);
        let mut line = if number == last {
            text.slice_to_cow(start..)
        } else {
            text.slice_to_cow(start..text.offset_of_line(number + 1))
        };
        if let Some(rest) = line.strip_suffix('\n') {
            let end = rest.strip_suffix('\r').unwrap_or(rest).len();
            line = match line {
                Cow::Borrowed(line) => Cow::Borrowed(&line[..end]),
                Cow::Owned(mut line) => {
                    line.truncate(end);
                    Cow::Owned(line)
                }
            };
        }
        Some(Self {
            line,
            start,
            byte: 0,
            utf16: 0,
        })
    }

    /// The bytes of the whole text that `length` units from the unit `utf16` of the line have. They end
    /// with the line.
    fn range(&mut self, utf16: usize, length: usize) -> Range<usize> {
        let rest = &self.line[self.byte..];
        // The last place can be past the one it was asked for, when that was inside of a character.
        let passed = byte_at(rest, utf16.saturating_sub(self.utf16));
        self.utf16 += utf16_at(rest, passed);
        self.byte += passed;
        let end = self.byte + byte_at(&rest[passed..], length);
        self.start + self.byte..self.start + end
    }
}

/// The tokens of the server in bytes of the text. Each says its place from the one before it, so none comes
/// before the last one. Those of an unknown kind and those without a text are left out. `None` when the server
/// has no tokens.
fn format_semantic_styles(
    text: &Rope,
    semantic_tokens_provider: Option<&SemanticTokensServerCapabilities>,
    tokens: &SemanticTokens,
) -> Option<Vec<Coloured>> {
    let semantic_tokens_provider = semantic_tokens_provider?;
    let semantic_legends = semantic_tokens_legend(semantic_tokens_provider);

    let mut coloured = Vec::with_capacity(tokens.data.len());
    let (mut number, mut column) = (0, 0);
    let mut line = LineWalk::of(text, number);
    for token in &tokens.data {
        if token.delta_line > 0 {
            number += token.delta_line as usize;
            column = 0;
            line = LineWalk::of(text, number);
        }
        column += token.delta_start as usize;
        // The text has got shorter since the server saw it, and the next tokens are further still.
        let Some(line) = &mut line else {
            break;
        };
        let kind = semantic_legends.token_types.get(token.token_type as usize);
        let range = line.range(column, token.length as usize);
        if let Some(kind) = kind
            && !range.is_empty()
        {
            coloured.push(Coloured {
                range,
                kind: kind.as_str().to_string(),
            });
        }
    }
    Some(coloured)
}

fn semantic_tokens_legend(
    semantic_tokens_provider: &SemanticTokensServerCapabilities,
) -> &SemanticTokensLegend {
    match semantic_tokens_provider {
        SemanticTokensServerCapabilities::SemanticTokensOptions(options) => {
            &options.legend
        }
        SemanticTokensServerCapabilities::SemanticTokensRegistrationOptions(
            options,
        ) => &options.semantic_tokens_options.legend,
    }
}

/// Whether the server has the ability: it can say so by `true` or by the options of it.
fn is_on<T>(ability: Option<&OneOf<bool, T>>) -> bool {
    match ability {
        Some(OneOf::Left(is_on)) => *is_on,
        Some(OneOf::Right(_)) => true,
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::{ids::VoltID, said::Sayer};
    use process::Environment;
    use serde_json::{Value, json};

    use super::*;

    /// What is coloured of the text by tokens of (lines, units of UTF-16, length, kind). The server knows
    /// the kinds 0 and 1.
    fn coloured(text: &str, tokens: &[[u32; 4]]) -> Vec<(Range<usize>, String)> {
        let provider = serde_json::from_value(json!({
            "legend": { "tokenTypes": ["type", "enumMember"], "tokenModifiers": [] },
        }))
        .unwrap();
        let data: Vec<_> = tokens
            .iter()
            .flat_map(|[line, start, length, kind]| {
                [*line, *start, *length, *kind, 0]
            })
            .collect();
        let tokens = serde_json::from_value(json!({ "data": data })).unwrap();
        let text = Rope::from(text);
        format_semantic_styles(&text, Some(&provider), &tokens)
            .unwrap()
            .into_iter()
            .map(|it| (it.range, it.kind))
            .collect()
    }

    #[test]
    fn a_token_is_placed_from_the_one_before_it() {
        let text = "ab 😀 cd\r\n\n  éf gh";
        let (a_type, member) = ("type".to_string(), "enumMember".to_string());
        assert_eq!(
            coloured(
                text,
                &[[0, 0, 2, 0], [0, 6, 2, 1], [2, 2, 2, 0], [0, 3, 2, 1]]
            ),
            [
                (0..2, a_type.clone()),
                (8..10, member.clone()),
                (15..18, a_type.clone()),
                (19..21, member.clone()),
            ]
        );
        // One of an unknown kind is left out, and the next one is placed from it.
        assert_eq!(
            coloured(text, &[[0, 3, 2, 7], [0, 3, 2, 0]]),
            [(8..10, a_type.clone())]
        );
        // A place inside of the smile is its end, and the next one is still counted from it.
        assert_eq!(
            coloured(text, &[[0, 4, 2, 0], [0, 0, 2, 0], [0, 2, 2, 1]]),
            [(7..9, a_type.clone()), (7..9, a_type), (8..10, member)]
        );
    }

    #[test]
    fn a_token_that_is_not_in_the_text_does_no_harm() {
        let a_type = "type".to_string();
        // Too long a token ends with its line, before the break. One past that end has nothing to colour.
        let text = "ab cd\r\nef";
        assert_eq!(
            coloured(text, &[[0, 3, 90, 0], [0, 50, 2, 0], [1, 1, u32::MAX, 0]]),
            [(3..5, a_type.clone()), (8..9, a_type.clone())]
        );
        // The text has no such line any more.
        assert_eq!(
            coloured(
                text,
                &[[0, 0, 2, 0], [2, 0, 2, 0], [u32::MAX, u32::MAX, 1, 0]]
            ),
            [(0..2, a_type)]
        );
        assert_eq!(coloured("", &[[0, 0, 1, 0], [1, 0, 1, 0]]), []);
    }

    /// Going over the line from its start for each token would take minutes.
    #[test]
    fn a_long_line_with_many_tokens_is_walked_once() {
        let count = 200_000;
        let text = "é = 1".repeat(count);
        let mut tokens = vec![[0, 5, 1, 0]; count];
        tokens[0][1] = 0;
        let coloured = coloured(&text, &tokens);
        assert_eq!(coloured.len(), count);
        assert_eq!(coloured[count - 1].0, text.len() - 6..text.len() - 4);
    }

    /// The files are the server's own by the protocol, when it names none.
    #[test]
    fn a_server_that_names_no_files_for_its_saves_is_told_of_its_own() {
        let volt = || VoltID {
            author: "test".to_string(),
            name: "volt".to_string(),
        };
        let sayer = Sayer::new();
        let (io_tx, _) = crossbeam_channel::unbounded();
        let mut host = PluginHostHandler::new(
            None,
            None,
            volt(),
            "Volt".to_string(),
            &vec![lsp_types::DocumentFilter {
                language: None,
                scheme: None,
                pattern: Some("**/*.txt".to_string()),
            }],
            sayer.clone(),
            PluginServerRpcHandler::new(volt(), None, None, io_tx),
            ServersRpc::new(sayer, Environment::inherited()),
        );
        let register = |host: &mut PluginHostHandler, selector: Value| {
            let options =
                json!({ "includeText": true, "documentSelector": selector });
            host.register_capability(lsp_types::Registration {
                id: "saves".to_string(),
                method: "textDocument/didSave".to_string(),
                register_options: Some(options),
            })
            .unwrap();
        };
        let told = |host: &PluginHostHandler| {
            ["/a.txt", "/b.md"]
                .map(|path| host.check_save_capability("", Path::new(path)))
        };
        assert_eq!(told(&host), [(false, false); 2]);
        register(&mut host, Value::Null);
        assert_eq!(told(&host), [(true, true), (false, false)]);
        register(&mut host, json!([{ "pattern": "**/*.md" }]));
        assert_eq!(told(&host), [(false, false), (true, true)]);
    }
}
