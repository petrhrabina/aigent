//! The questions of an open document to the language servers that see it. They wait in the queue of its
//! changes, and each can be given up.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use encoding::rope_text_pos::RopeTextPosition;
use floem_editor_core::buffer::rope_text::RopeTextRef;
use floem_rope::Rope;
use futures::channel::oneshot;
use lsp_types::{Diagnostic, FormattingOptions, GotoDefinitionResponse, Position};
use parking_lot::Mutex;
use serde::de::DeserializeOwned;

use crate::{
    Abilities, ActionSteps, Asked, CodeAction, CodeDiagnostic, Coloured,
    Completions, CopyEnded, Definition, Error, FilesEdit, Highlight, Hint, Hover,
    Indent, LanguageServers, PluginId, Relation, RenameTarget, RpcError, ServerItem,
    Signatures, Symbol, TextChange, Utf16Position, ids::RequestId,
    requests::ServersRpc, told,
};

/// How far a question is.
enum Stage {
    /// Behind the changes before it, which the servers have not been told of yet.
    InQueue,
    Asked(ServersRpc, RequestId),
    /// It is answered, or nobody waits for the answer any more.
    Done,
}

/// Tells the servers that nobody waits for the answer any more, unless it came.
struct Waiting(Arc<Mutex<Stage>>);

impl Drop for Waiting {
    fn drop(&mut self) {
        let stage = std::mem::replace(&mut *self.0.lock(), Stage::Done);
        if let Stage::Asked(servers, id) = stage {
            servers.cancel(id);
        }
    }
}

type Answered<T> = Result<T, RpcError>;

/// Takes the answer. Only the first one counts, and without any the question ends as the servers do.
struct Reply<T>(Arc<Mutex<Option<oneshot::Sender<Answered<T>>>>>);

impl<T> Clone for Reply<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Reply<T> {
    fn end(self, answer: Answered<T>) {
        let sender = self.0.lock().take();
        if sender.is_some_and(|it| it.send(answer).is_err()) {
            tracing::trace!("nobody waits for the answer of a language server");
        }
    }
}

/// One question about a document, on its way in the queue of its changes.
/// [`ToldDocument::ask`](crate::ToldDocument::ask) asks it.
pub struct Question(Box<Ask>);

/// Asks the servers, `None` when the folder has none, about the text.
type Ask = dyn FnOnce(Option<&ServersRpc>, &Rope) + Send;

impl Question {
    pub(crate) fn ask(self, servers: Option<&ServersRpc>, text: &Rope) {
        (self.0)(servers, text);
    }
}

/// Puts a question behind the changes before it. It is dropped when the document has ended.
type InOrder = Box<dyn Fn(Question) -> Result<(), CopyEnded> + Send>;

/// The questions about one document to the servers of its folder.
pub struct LocalQuestions {
    in_order: InOrder,
    cwd: PathBuf,
    path: PathBuf,
}

impl LocalQuestions {
    /// `path` is the whole one of the document, `cwd` its folder. `in_order` gives each question to the
    /// [`ToldDocument`](crate::ToldDocument) after the changes before it, so that the servers answer
    /// about the text that the document had when it asked.
    #[must_use]
    pub fn new(
        cwd: PathBuf,
        path: PathBuf,
        in_order: impl Fn(Question) -> Result<(), CopyEnded> + Send + 'static,
    ) -> Self {
        Self {
            in_order: Box::new(in_order),
            cwd,
            path,
        }
    }

    /// Has the servers asked by `ask`, and `read` turns their answer into ours.
    fn ask_servers<R: Send + 'static, T: Default + Send + 'static>(
        &self,
        ask: impl FnOnce(&ServersRpc, &Rope, Reply<R>) + Send + 'static,
        read: impl FnOnce(R) -> T + Send + 'static,
    ) -> Result<Asked<T>, CopyEnded> {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let (sender, answer) = oneshot::channel();
        let reply = Reply(Arc::new(Mutex::new(Some(sender))));
        let stage = Arc::new(Mutex::new(Stage::InQueue));
        let waiting = Waiting(stage.clone());
        (self.in_order)(Question(Box::new(move |servers, text| {
            // Held until it is asked, so that it cannot be given up before that.
            let mut stage = stage.lock();
            if matches!(*stage, Stage::Done) {
                return;
            }
            let Some(servers) = servers else {
                return reply.end(Err(RpcError {
                    code: 0,
                    message: RpcError::HAS_STOPPED.to_string(),
                }));
            };
            let id = LAST.fetch_add(1, Ordering::Relaxed);
            *stage = Stage::Asked(servers.clone(), id);
            ask(&servers.for_request(id), text, reply);
        })))?;
        Ok(Box::pin(async move {
            // It moves here, as its drop is what gives the question up.
            let waiting = waiting;
            let answer = answer.await;
            *waiting.0.lock() = Stage::Done;
            match answer {
                // The document or the servers have dropped the question with their end.
                Err(oneshot::Canceled) => Err(Error::Ended),
                Ok(Ok(answer)) => Ok(read(answer)),
                Ok(Err(error)) if error.is_outdated() => Err(Error::OutOfStep),
                // No server is for the file, or it has nothing to say.
                Ok(Err(error)) if error.is_expected() => Ok(T::default()),
                Ok(Err(error)) => Err(Error::Failed(error)),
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
            move |servers, _, reply| {
                servers.abilities(&path, move |it| reply.end(it));
            },
            |it| it,
        )
    }

    fn complete(
        &self,
        at: Utf16Position,
        typed: Option<String>,
    ) -> Result<Asked<Completions>, CopyEnded> {
        let (path, at) = (self.path.clone(), told::to_lsp(at));
        self.ask_servers(
            move |servers, _, reply| {
                servers.completion(&path, at, typed, move |server, it| {
                    reply.end(it.map(|it| (server, it)));
                });
            },
            |(server, it)| told::completions(server, it),
        )
    }

    fn resolve_completion(
        &self,
        item: &ServerItem,
    ) -> Result<Asked<Vec<TextChange>>, CopyEnded> {
        let server = PluginId(item.server);
        let item: lsp_types::CompletionItem = match Self::item(item) {
            Ok(item) => item,
            Err(error) => return Ok(wrong(error)),
        };
        self.ask_servers(
            move |servers, _, reply| {
                servers.completion_resolve(server, item, move |it| reply.end(it));
            },
            |item| {
                let edits = item.additional_text_edits.unwrap_or_default();
                edits.into_iter().map(told::change).collect()
            },
        )
    }

    fn hover(&self, at: Utf16Position) -> Result<Asked<Option<Hover>>, CopyEnded> {
        let (path, at) = (self.path.clone(), told::to_lsp(at));
        self.ask_servers(
            move |servers, _, reply| {
                servers.hover(&path, at, move |_, it| reply.end(it));
            },
            told::hover,
        )
    }

    fn definitions(
        &self,
        at: Utf16Position,
    ) -> Result<Asked<Vec<Definition>>, CopyEnded> {
        let (path, at) = (self.path.clone(), told::to_lsp(at));
        let cwd = self.cwd.clone();
        self.ask_servers(
            move |servers, _, reply| {
                servers.get_definition(&path, at, move |_, it| reply.end(it));
            },
            move |it| told::definitions(&cwd, it),
        )
    }

    fn signatures(
        &self,
        at: Utf16Position,
        typed: Option<String>,
    ) -> Result<Asked<Option<Signatures>>, CopyEnded> {
        let (path, at) = (self.path.clone(), told::to_lsp(at));
        self.ask_servers(
            move |servers, _, reply| {
                servers.signature_help(&path, at, typed, move |_, it| reply.end(it));
            },
            told::signatures,
        )
    }

    fn highlights(
        &self,
        at: Utf16Position,
    ) -> Result<Asked<Vec<Highlight>>, CopyEnded> {
        let (path, at) = (self.path.clone(), told::to_lsp(at));
        self.ask_servers(
            move |servers, _, reply| {
                servers
                    .get_document_highlights(&path, at, move |_, it| reply.end(it));
            },
            |it| {
                let all = it.unwrap_or_default().into_iter();
                all.map(|it| told::highlight(&it)).collect()
            },
        )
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
        let diagnostics = diagnostics.collect();
        let (path, range) = (self.path.clone(), told::range_to_lsp(range));
        self.ask_servers(
            move |servers, _, reply| {
                servers.get_code_actions(
                    &path,
                    range,
                    diagnostics,
                    move |server, it| reply.end(it.map(|it| (server, it))),
                );
            },
            |(server, all)| {
                let all = all.into_iter();
                all.filter_map(|it| told::action(server, it)).collect()
            },
        )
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
        let asked = self.ask_servers(
            move |servers, _, reply| {
                servers.action_resolve(action, server, move |it| reply.end(it));
            },
            move |it| Some(told::steps(&cwd, server, it.edit, it.command)),
        )?;
        Ok(Box::pin(async move {
            asked.await?.unwrap_or_else(|| Ok(ActionSteps::default()))
        }))
    }

    fn run_command(&self, command: &ServerItem) -> Result<Asked<()>, CopyEnded> {
        let server = PluginId(command.server);
        let command = match Self::item(command) {
            Ok(command) => command,
            Err(error) => return Ok(wrong(error)),
        };
        self.ask_servers(
            move |servers, _, reply| {
                servers.execute_command(server, command, move |it| reply.end(it));
            },
            // What a command returns is for who knows what it does.
            |_| (),
        )
    }

    fn prepare_rename(
        &self,
        at: Utf16Position,
    ) -> Result<Asked<Option<RenameTarget>>, CopyEnded> {
        let (path, at) = (self.path.clone(), told::to_lsp(at));
        self.ask_servers(
            move |servers, _, reply| {
                servers.prepare_rename(&path, at, move |_, it| reply.end(it));
            },
            told::rename_target,
        )
    }

    fn rename(
        &self,
        at: Utf16Position,
        new_name: &str,
    ) -> Result<Asked<FilesEdit>, CopyEnded> {
        let (path, at) = (self.path.clone(), told::to_lsp(at));
        let (cwd, new_name) = (self.cwd.clone(), new_name.to_string());
        let asked = self.ask_servers(
            move |servers, _, reply| {
                servers.rename(&path, at, new_name, move |_, it| reply.end(it));
            },
            move |it| Some(told::files_edit(&cwd, it)),
        )?;
        Ok(Box::pin(async move {
            asked.await?.unwrap_or_else(|| Ok(FilesEdit::default()))
        }))
    }

    fn related(
        &self,
        relation: Relation,
        at: Utf16Position,
    ) -> Result<Asked<Vec<Definition>>, CopyEnded> {
        use GotoDefinitionResponse::Array;
        let (path, at) = (self.path.clone(), told::to_lsp(at));
        let cwd = self.cwd.clone();
        self.ask_servers(
            move |servers, _, reply| match relation {
                Relation::References => {
                    servers.get_references(&path, at, move |_, it| {
                        reply.end(it.map(Array));
                    });
                }
                Relation::Implementations => {
                    servers.go_to_implementation(&path, at, move |_, it| {
                        let places = |it: Option<_>| it.unwrap_or(Array(Vec::new()));
                        reply.end(it.map(places));
                    });
                }
                Relation::Types => {
                    servers
                        .get_type_definition(&path, at, move |_, it| reply.end(it));
                }
            },
            move |places| told::definitions(&cwd, places),
        )
    }

    fn symbols(&self) -> Result<Asked<Vec<Symbol>>, CopyEnded> {
        let path = self.path.clone();
        self.ask_servers(
            move |servers, _, reply| {
                servers.get_document_symbols(&path, move |_, it| reply.end(it));
            },
            told::symbols,
        )
    }

    fn find_symbols(&self, query: &str) -> Result<Asked<Vec<Symbol>>, CopyEnded> {
        let (path, query) = (self.path.clone(), query.to_string());
        let cwd = self.cwd.clone();
        self.ask_servers(
            move |servers, _, reply| {
                servers
                    .get_workspace_symbols(&path, query, move |_, it| reply.end(it));
            },
            move |it| told::found_symbols(&cwd, it),
        )
    }

    fn format(
        &self,
        range: Option<Range<Utf16Position>>,
        indent: Indent,
    ) -> Result<Asked<Vec<TextChange>>, CopyEnded> {
        let path = self.path.clone();
        let range = range.map(told::range_to_lsp);
        let options = FormattingOptions {
            tab_size: indent.width,
            insert_spaces: !indent.is_by_tabs,
            ..FormattingOptions::default()
        };
        self.ask_servers(
            move |servers, _, reply| {
                servers.get_document_formatting(
                    &path,
                    range,
                    options,
                    move |_, it| {
                        reply.end(it);
                    },
                );
            },
            |edits| edits.into_iter().map(told::change).collect(),
        )
    }

    fn hints(&self) -> Result<Asked<Vec<Hint>>, CopyEnded> {
        let path = self.path.clone();
        self.ask_servers(
            move |servers, text, reply| {
                let end = RopeTextRef::new(text).offset_to_position(text.len());
                let whole = lsp_types::Range::new(Position::new(0, 0), end);
                servers.get_inlay_hints(&path, whole, move |_, it| reply.end(it));
            },
            |hints: Vec<_>| hints.into_iter().map(told::hint).collect(),
        )
    }

    fn colours(&self) -> Result<Asked<Vec<Coloured>>, CopyEnded> {
        let path = self.path.clone();
        self.ask_servers(
            move |servers, text, reply| {
                let (text, asked) = (text.clone(), servers.clone());
                servers.get_semantic_tokens(&path, move |server, it| match it {
                    Ok(tokens) => {
                        let end = Box::new(move |it| reply.end(it));
                        asked.format_semantic_tokens(server, tokens, text, end);
                    }
                    Err(error) => reply.end(Err(error)),
                });
            },
            |it| it,
        )
    }
}
