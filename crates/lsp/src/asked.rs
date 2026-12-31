//! The questions of an open document to the language servers that see it. They wait in the queue of its
//! changes, and each can be given up.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use futures::channel::oneshot;
use lsp_types::{Diagnostic, FormattingOptions, GotoDefinitionResponse};
use parking_lot::Mutex;
use root::Line;
use rpc::{
    RequestId,
    plugin::PluginId,
    proxy::{ProxyNotification, ProxyRequest, ProxyResponse},
};
use serde::de::DeserializeOwned;

use crate::{
    Abilities, ActionSteps, Asked, CodeAction, CodeDiagnostic, Coloured,
    Completions, CopyEnded, Definition, Error, FilesEdit, Highlight, Hint, Hover,
    Indent, LanguageServers, Relation, RenameTarget, ServerItem, Signatures, Symbol,
    TextChange, Utf16Position, told,
};

/// How far a question is.
#[derive(Clone, Copy)]
enum Stage {
    /// Behind the changes before it, which the servers have not been told of yet.
    InQueue,
    Asked(RequestId),
    /// It is answered, or nobody waits for the answer any more.
    Done,
}

/// Tells the servers that nobody waits for the answer any more, unless it came.
struct Waiting {
    line: Line,
    stage: Arc<Mutex<Stage>>,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let stage = std::mem::replace(&mut *self.stage.lock(), Stage::Done);
        if let Stage::Asked(id) = stage {
            self.line.tell(ProxyNotification::LspCancel { id });
        }
    }
}

/// Does something once the servers have been told of all the changes before it. It is dropped when the
/// document has ended.
type InOrder = Box<dyn Fn(Box<dyn FnOnce() + Send>) + Send>;

/// The questions about one document to the servers in the proxy of its folder.
pub struct LocalQuestions {
    line: Line,
    in_order: InOrder,
    cwd: PathBuf,
    path: PathBuf,
}

impl LocalQuestions {
    /// `path` is the whole one of the document, `cwd` the folder of the proxy that `line` leads to.
    /// `in_order` does what it is given on the thread that tells the servers of the changes, so that
    /// they answer about the text that the document had when it asked.
    #[must_use]
    pub fn new(
        line: Line,
        cwd: PathBuf,
        path: PathBuf,
        in_order: impl Fn(Box<dyn FnOnce() + Send>) + Send + 'static,
    ) -> Self {
        Self {
            line,
            in_order: Box::new(in_order),
            cwd,
            path,
        }
    }

    fn check(&self) -> Result<(), CopyEnded> {
        if self.line.has_ended() {
            Err(CopyEnded)
        } else {
            Ok(())
        }
    }

    /// Asks the servers. `read` takes the answer apart, `None` when it is one to another question.
    fn ask_servers<T: Default + Send + 'static>(
        &self,
        request: ProxyRequest,
        read: impl FnOnce(ProxyResponse) -> Option<T> + Send + 'static,
    ) -> Result<Asked<T>, CopyEnded> {
        self.check()?;
        let (sender, answer) = oneshot::channel();
        let stage = Arc::new(Mutex::new(Stage::InQueue));
        let (line, asked) = (self.line.clone(), stage.clone());
        (self.in_order)(Box::new(move || {
            let mut asked = asked.lock();
            if matches!(*asked, Stage::Done) {
                return;
            }
            let id = line.ask_with(request, move |result| {
                if sender.send(result).is_err() {
                    tracing::trace!(
                        "nobody waits for the answer of a language server"
                    );
                }
            });
            *asked = Stage::Asked(id);
        }));
        let waiting = Waiting {
            line: self.line.clone(),
            stage,
        };
        Ok(Box::pin(async move {
            // It moves here, as its drop is what gives the question up.
            let waiting = waiting;
            let answer = answer.await;
            *waiting.stage.lock() = Stage::Done;
            match answer {
                // The document or the proxy has dropped the question with its end.
                Err(oneshot::Canceled) => Err(Error::Ended),
                Ok(Ok(answer)) => {
                    read(answer).ok_or(Error::Failed(root::Error::Unexpected))
                }
                Ok(Err(error)) if error.is_outdated() => Err(Error::OutOfStep),
                // No server is for the file, or it has nothing to say.
                Ok(Err(error)) if error.is_expected() => Ok(T::default()),
                Ok(Err(error)) => Err(Error::Failed(root::Error::Refused(error))),
            }
        }))
    }

    /// The item as the server has sent it.
    fn item<T: DeserializeOwned>(item: &ServerItem) -> Result<T, Error> {
        serde_json::from_value(item.item.clone()).map_err(|error| {
            // Only what a server has sent is ever kept, so this is a fault of ours.
            Error::Unreadable(error.into())
        })
    }
}

/// An answer that is an error at once.
fn wrong<T: Send + 'static>(error: Error) -> Asked<T> {
    Box::pin(async move { Err(error) })
}

impl LanguageServers for LocalQuestions {
    fn abilities(&self) -> Result<Asked<Abilities>, CopyEnded> {
        let path = self.path.clone();
        self.ask_servers(
            ProxyRequest::GetAbilities { path },
            |answer| match answer {
                ProxyResponse::GetAbilitiesResponse { abilities } => {
                    Some(told::abilities(abilities))
                }
                _ => None,
            },
        )
    }

    fn complete(
        &self,
        at: Utf16Position,
        typed: Option<String>,
    ) -> Result<Asked<Completions>, CopyEnded> {
        let request = ProxyRequest::GetCompletions {
            path: self.path.clone(),
            position: told::to_lsp(at),
            typed,
        };
        self.ask_servers(request, |answer| match answer {
            ProxyResponse::GetCompletionsResponse { plugin_id, resp } => {
                Some(told::completions(plugin_id, resp))
            }
            _ => None,
        })
    }

    fn resolve_completion(
        &self,
        item: &ServerItem,
    ) -> Result<Asked<Vec<TextChange>>, CopyEnded> {
        let completion_item = match Self::item(item) {
            Ok(item) => Box::new(item),
            Err(error) => return Ok(wrong(error)),
        };
        let request = ProxyRequest::CompletionResolve {
            plugin_id: PluginId(item.server),
            completion_item,
        };
        self.ask_servers(request, |answer| match answer {
            ProxyResponse::CompletionResolveResponse { item } => {
                let edits = item.additional_text_edits.unwrap_or_default();
                Some(edits.into_iter().map(told::change).collect())
            }
            _ => None,
        })
    }

    fn hover(&self, at: Utf16Position) -> Result<Asked<Option<Hover>>, CopyEnded> {
        let request = ProxyRequest::GetHover {
            request_id: 0,
            path: self.path.clone(),
            position: told::to_lsp(at),
        };
        self.ask_servers(request, |answer| match answer {
            ProxyResponse::HoverResponse { hover, .. } => Some(told::hover(hover)),
            _ => None,
        })
    }

    fn definitions(
        &self,
        at: Utf16Position,
    ) -> Result<Asked<Vec<Definition>>, CopyEnded> {
        let request = ProxyRequest::GetDefinition {
            request_id: 0,
            path: self.path.clone(),
            position: told::to_lsp(at),
        };
        let cwd = self.cwd.clone();
        self.ask_servers(request, move |answer| match answer {
            ProxyResponse::GetDefinitionResponse { definition, .. } => {
                Some(told::definitions(&cwd, definition))
            }
            _ => None,
        })
    }

    fn signatures(
        &self,
        at: Utf16Position,
        typed: Option<String>,
    ) -> Result<Asked<Option<Signatures>>, CopyEnded> {
        let request = ProxyRequest::GetSignature {
            path: self.path.clone(),
            position: told::to_lsp(at),
            typed,
        };
        self.ask_servers(request, |answer| match answer {
            ProxyResponse::GetSignatureResponse { help } => {
                Some(told::signatures(help))
            }
            _ => None,
        })
    }

    fn highlights(
        &self,
        at: Utf16Position,
    ) -> Result<Asked<Vec<Highlight>>, CopyEnded> {
        let request = ProxyRequest::GetDocumentHighlights {
            path: self.path.clone(),
            position: told::to_lsp(at),
        };
        self.ask_servers(request, |answer| match answer {
            ProxyResponse::GetDocumentHighlights { highlights } => {
                let all = highlights.unwrap_or_default().into_iter();
                Some(all.map(|it| told::highlight(&it)).collect())
            }
            _ => None,
        })
    }

    fn actions(
        &self,
        range: Range<Utf16Position>,
        diagnostics: Vec<CodeDiagnostic>,
    ) -> Result<Asked<Vec<CodeAction>>, CopyEnded> {
        let diagnostics = diagnostics.into_iter().filter_map(|about| {
            let sent = serde_json::from_value::<Diagnostic>(about.item);
            let mut diagnostic = sent
                .inspect_err(|error| {
                    // Some of them have none, as those that a test has made up.
                    tracing::debug!(%error, "a diagnostic cannot be sent back");
                })
                .ok()?;
            diagnostic.range = told::range_to_lsp(about.range);
            Some(diagnostic)
        });
        let request = ProxyRequest::GetCodeActions {
            path: self.path.clone(),
            range: told::range_to_lsp(range),
            diagnostics: diagnostics.collect(),
        };
        self.ask_servers(request, |answer| match answer {
            ProxyResponse::GetCodeActionsResponse { plugin_id, resp } => {
                let all = resp.into_iter();
                Some(all.filter_map(|it| told::action(plugin_id, it)).collect())
            }
            _ => None,
        })
    }

    fn resolve_action(
        &self,
        action: &ServerItem,
    ) -> Result<Asked<ActionSteps>, CopyEnded> {
        use lsp_types::CodeActionOrCommand::{CodeAction, Command};
        let server = PluginId(action.server);
        let cwd = self.cwd.clone();
        let done = |steps| Ok(Box::pin(async move { steps }) as Asked<ActionSteps>);
        let action = match Self::item(action) {
            Ok(CodeAction(action)) => action,
            Ok(Command(command)) => {
                let steps = told::steps(&cwd, server, None, Some(command));
                return done(steps);
            }
            Err(error) => return Ok(wrong(error)),
        };
        // One that says what it does is whole. Of the others only the server knows the rest.
        if action.edit.is_some() || action.data.is_none() {
            return done(told::steps(&cwd, server, action.edit, action.command));
        }
        let request = ProxyRequest::CodeActionResolve {
            plugin_id: server,
            action_item: Box::new(action),
        };
        let asked = self.ask_servers(request, move |answer| match answer {
            ProxyResponse::CodeActionResolveResponse { item } => {
                Some(Some(told::steps(&cwd, server, item.edit, item.command)))
            }
            _ => None,
        })?;
        Ok(Box::pin(async move {
            asked.await?.unwrap_or_else(|| Ok(ActionSteps::default()))
        }))
    }

    fn run_command(&self, command: &ServerItem) -> Result<Asked<()>, CopyEnded> {
        let plugin_id = PluginId(command.server);
        let command = match Self::item(command) {
            Ok(command) => command,
            Err(error) => return Ok(wrong(error)),
        };
        let request = ProxyRequest::ExecuteCommand { plugin_id, command };
        self.ask_servers(request, |answer| match answer {
            ProxyResponse::Success {} => Some(()),
            _ => None,
        })
    }

    fn prepare_rename(
        &self,
        at: Utf16Position,
    ) -> Result<Asked<Option<RenameTarget>>, CopyEnded> {
        let request = ProxyRequest::PrepareRename {
            path: self.path.clone(),
            position: told::to_lsp(at),
        };
        self.ask_servers(request, |answer| match answer {
            ProxyResponse::PrepareRename { resp } => Some(told::rename_target(resp)),
            _ => None,
        })
    }

    fn rename(
        &self,
        at: Utf16Position,
        new_name: &str,
    ) -> Result<Asked<FilesEdit>, CopyEnded> {
        let request = ProxyRequest::Rename {
            path: self.path.clone(),
            position: told::to_lsp(at),
            new_name: new_name.to_string(),
        };
        let cwd = self.cwd.clone();
        let asked = self.ask_servers(request, move |answer| match answer {
            ProxyResponse::Rename { edit } => {
                Some(Some(told::files_edit(&cwd, edit)))
            }
            _ => None,
        })?;
        Ok(Box::pin(async move {
            asked.await?.unwrap_or_else(|| Ok(FilesEdit::default()))
        }))
    }

    fn related(
        &self,
        relation: Relation,
        at: Utf16Position,
    ) -> Result<Asked<Vec<Definition>>, CopyEnded> {
        let (path, position) = (self.path.clone(), told::to_lsp(at));
        let request = match relation {
            Relation::References => ProxyRequest::GetReferences { path, position },
            Relation::Implementations => {
                ProxyRequest::GotoImplementation { path, position }
            }
            Relation::Types => ProxyRequest::GetTypeDefinition {
                request_id: 0,
                path,
                position,
            },
        };
        let cwd = self.cwd.clone();
        self.ask_servers(request, move |answer| {
            let places = match answer {
                ProxyResponse::GetReferencesResponse { references } => {
                    GotoDefinitionResponse::Array(references)
                }
                ProxyResponse::GotoImplementationResponse { resp, .. } => {
                    resp.unwrap_or(GotoDefinitionResponse::Array(Vec::new()))
                }
                ProxyResponse::GetTypeDefinition { definition, .. } => definition,
                _ => return None,
            };
            Some(told::definitions(&cwd, places))
        })
    }

    fn symbols(&self) -> Result<Asked<Vec<Symbol>>, CopyEnded> {
        let path = self.path.clone();
        let request = ProxyRequest::GetDocumentSymbols { path };
        self.ask_servers(request, |answer| match answer {
            ProxyResponse::GetDocumentSymbols { resp } => Some(told::symbols(resp)),
            _ => None,
        })
    }

    fn find_symbols(&self, query: &str) -> Result<Asked<Vec<Symbol>>, CopyEnded> {
        let request = ProxyRequest::GetWorkspaceSymbols {
            path: self.path.clone(),
            query: query.to_string(),
        };
        let cwd = self.cwd.clone();
        self.ask_servers(request, move |answer| match answer {
            ProxyResponse::GetWorkspaceSymbols { symbols } => {
                Some(told::found_symbols(&cwd, symbols))
            }
            _ => None,
        })
    }

    fn format(
        &self,
        range: Option<Range<Utf16Position>>,
        indent: Indent,
    ) -> Result<Asked<Vec<TextChange>>, CopyEnded> {
        let request = ProxyRequest::GetDocumentFormatting {
            path: self.path.clone(),
            range: range.map(told::range_to_lsp),
            options: FormattingOptions {
                tab_size: indent.width,
                insert_spaces: !indent.is_by_tabs,
                ..FormattingOptions::default()
            },
        };
        self.ask_servers(request, |answer| match answer {
            ProxyResponse::GetDocumentFormatting { edits } => {
                Some(edits.into_iter().map(told::change).collect())
            }
            _ => None,
        })
    }

    fn hints(&self) -> Result<Asked<Vec<Hint>>, CopyEnded> {
        let path = self.path.clone();
        self.ask_servers(ProxyRequest::GetInlayHints { path }, |answer| match answer
        {
            ProxyResponse::GetInlayHints { hints } => {
                Some(hints.into_iter().map(told::hint).collect())
            }
            _ => None,
        })
    }

    fn colours(&self) -> Result<Asked<Vec<Coloured>>, CopyEnded> {
        let path = self.path.clone();
        let request = ProxyRequest::GetSemanticTokens { path };
        self.ask_servers(request, |answer| match answer {
            ProxyResponse::GetSemanticTokens { styles } => {
                let all = styles.styles.into_iter();
                let coloured = all.filter_map(|it| {
                    let kind = it.style.fg_color?;
                    let range = it.start..it.end;
                    Some(Coloured { range, kind })
                });
                Some(coloured.collect())
            }
            _ => None,
        })
    }
}
