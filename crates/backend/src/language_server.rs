//! What language servers say, in the terms of `domain`.

use std::ops::Range;
use std::path::Path;

use app_types::hover::{escape_markdown, hover_markdown};
use domain::{
    Abilities, ActionSteps, BackendError, CodeAction, CodeDiagnostic, Completion,
    Completions, CopyError, Definition, EditOfFile, FileDiagnostics, FilesEdit,
    Highlight, Hint, Hover, Parameter, ParameterLabel, RenameTarget, ServerItem,
    ServerWork, Severity, Signature, Signatures, Symbol, TextChange, Utf16Position,
};
use lsp_types::{
    Diagnostic, DiagnosticSeverity, NumberOrString, Position,
    PublishDiagnosticsParams, SymbolKind, WorkDoneProgress,
};
use rpc::plugin::PluginId;
use serde::Serialize;
use serde_json::Value;

/// The versions of the protocol have a sign, ours begin at zero.
pub(crate) fn number(version: i32) -> u64 {
    version.max(0).unsigned_abs().into()
}

/// The path from the folder of the proxy, or the whole one of a file outside of it.
pub(crate) fn path_from(cwd: &Path, path: &Path) -> String {
    let inside = path.strip_prefix(cwd).unwrap_or(path);
    inside.to_string_lossy().into_owned()
}

/// `None` for what is no file of this computer: nothing can show it.
pub(crate) fn diagnostics_of(
    cwd: &Path,
    server: PluginId,
    told: PublishDiagnosticsParams,
) -> Option<FileDiagnostics> {
    let Ok(path) = told.uri.to_file_path() else {
        tracing::debug!(uri = %told.uri, "diagnostics of what is no file");
        return None;
    };
    Some(FileDiagnostics {
        cwd: cwd.to_path_buf(),
        path: path_from(cwd, &path),
        server: server.0,
        revision: told.version.map(number),
        items: told.diagnostics.into_iter().map(diagnostic).collect(),
    })
}

fn diagnostic(it: Diagnostic) -> CodeDiagnostic {
    let item = kept(&it);
    CodeDiagnostic {
        range: range(it.range),
        severity: match it.severity {
            Some(DiagnosticSeverity::WARNING) => Severity::Warning,
            Some(DiagnosticSeverity::INFORMATION) => Severity::Info,
            Some(DiagnosticSeverity::HINT) => Severity::Hint,
            // One that does not say is taken for the worst.
            _ => Severity::Error,
        },
        code: it.code.map(|code| match code {
            NumberOrString::Number(number) => number.to_string(),
            NumberOrString::String(text) => text,
        }),
        source: it.source,
        message: it.message,
        item,
    }
}

/// What the server gets back later.
fn kept(it: &impl Serialize) -> Value {
    serde_json::to_value(it).unwrap_or_else(|error| {
        // It came as JSON.
        tracing::error!(%error, "what a language server has sent cannot be kept");
        Value::Null
    })
}

fn position(it: Position) -> Utf16Position {
    Utf16Position {
        line: it.line,
        column: it.character,
    }
}

fn range(it: lsp_types::Range) -> Range<Utf16Position> {
    position(it.start)..position(it.end)
}

pub(crate) fn to_lsp(it: Utf16Position) -> Position {
    Position::new(it.line, it.column)
}

pub(crate) fn range_to_lsp(it: Range<Utf16Position>) -> lsp_types::Range {
    lsp_types::Range::new(to_lsp(it.start), to_lsp(it.end))
}

pub(crate) fn abilities(it: rpc::proxy::Abilities) -> Abilities {
    Abilities {
        completes: it.completes,
        resolves_completions: it.resolves_completions,
        completion_triggers: it.completion_triggers,
        signature_triggers: it.signature_triggers,
        explains_calls: it.explains_calls,
        hovers: it.hovers,
        defines: it.defines,
        highlights: it.highlights,
        acts: it.acts,
        renames: it.renames,
        prepares_rename: it.prepares_rename,
        hints: it.hints,
        colours: it.colours,
        finds_references: it.finds_references,
        finds_implementations: it.finds_implementations,
        finds_types: it.finds_types,
        lists_symbols: it.lists_symbols,
        finds_symbols: it.finds_symbols,
        formats: it.formats,
        formats_ranges: it.formats_ranges,
    }
}

pub(crate) fn change(edit: lsp_types::TextEdit) -> TextChange {
    TextChange {
        range: range(edit.range),
        text: edit.new_text,
    }
}

fn markdown(it: lsp_types::Documentation) -> String {
    use lsp_types::{Documentation, MarkupKind};
    match it {
        Documentation::String(text) => escape_markdown(&text),
        Documentation::MarkupContent(it) => match it.kind {
            MarkupKind::PlainText => escape_markdown(&it.value),
            MarkupKind::Markdown => it.value,
        },
    }
}

pub(crate) fn completions(
    server: PluginId,
    answer: lsp_types::CompletionResponse,
) -> Completions {
    let (items, is_incomplete) = match answer {
        lsp_types::CompletionResponse::Array(items) => (items, false),
        lsp_types::CompletionResponse::List(it) => (it.items, it.is_incomplete),
    };
    let items = items.into_iter().map(|it| completion(server, it));
    Completions {
        items: items.collect(),
        is_incomplete,
    }
}

fn completion(server: PluginId, it: lsp_types::CompletionItem) -> Completion {
    use lsp_types::{
        CompletionItemTag, CompletionTextEdit, InsertTextFormat, InsertTextMode,
    };
    let item = ServerItem {
        server: server.0,
        item: kept(&it),
    };
    let tags = it.tags.unwrap_or_default();
    // An edit over what is after the caret too is what `insert` avoids: the user goes on writing.
    let (text, place) = match it.text_edit {
        Some(CompletionTextEdit::Edit(edit)) => {
            (edit.new_text, Some(range(edit.range)))
        }
        Some(CompletionTextEdit::InsertAndReplace(edit)) => {
            (edit.new_text, Some(range(edit.insert)))
        }
        None => (it.insert_text.unwrap_or_else(|| it.label.clone()), None),
    };
    let (beside, description) = match it.label_details {
        Some(details) => (details.detail, details.description),
        None => (None, None),
    };
    Completion {
        label: it.label.clone() + beside.as_deref().unwrap_or_default(),
        detail: description.or(it.detail),
        documentation: it.documentation.map(markdown),
        filter: Some(it.filter_text.unwrap_or(it.label)),
        sort: it.sort_text,
        is_deprecated: it.deprecated == Some(true)
            || tags.contains(&CompletionItemTag::DEPRECATED),
        text,
        range: place,
        is_snippet: it.insert_text_format == Some(InsertTextFormat::SNIPPET),
        is_indented: it.insert_text_mode == Some(InsertTextMode::AS_IS),
        additional: it
            .additional_text_edits
            .map(|edits| edits.into_iter().map(change).collect()),
        has_more: it.data.is_some(),
        item,
    }
}

pub(crate) fn hover(it: lsp_types::Hover) -> Option<Hover> {
    let place = it.range.map(range);
    let markdown = hover_markdown(it);
    let is_empty = markdown.trim().is_empty();
    (!is_empty).then_some(Hover {
        markdown,
        range: place,
    })
}

pub(crate) fn definitions(
    cwd: &Path,
    answer: lsp_types::GotoDefinitionResponse,
) -> Vec<Definition> {
    use lsp_types::{GotoDefinitionResponse, Location};
    let of_location = |it: Location| (it.uri, it.range, None);
    let places: Vec<_> = match answer {
        GotoDefinitionResponse::Scalar(it) => vec![of_location(it)],
        GotoDefinitionResponse::Array(all) => {
            all.into_iter().map(of_location).collect()
        }
        GotoDefinitionResponse::Link(all) => {
            let links = all.into_iter().map(|it| {
                let origin = it.origin_selection_range;
                (it.target_uri, it.target_selection_range, origin)
            });
            links.collect()
        }
    };
    let found = places.into_iter().filter_map(|(uri, place, origin)| {
        let Ok(path) = uri.to_file_path() else {
            tracing::debug!(%uri, "a definition is in what is no file");
            return None;
        };
        Some(Definition {
            path: path_from(cwd, &path),
            range: range(place),
            origin: origin.map(range),
        })
    });
    found.collect()
}

fn kind(it: SymbolKind) -> &'static str {
    match it {
        SymbolKind::FILE => "file",
        SymbolKind::MODULE => "module",
        SymbolKind::NAMESPACE => "namespace",
        SymbolKind::PACKAGE => "package",
        SymbolKind::CLASS => "class",
        SymbolKind::METHOD => "method",
        SymbolKind::PROPERTY => "property",
        SymbolKind::FIELD => "field",
        SymbolKind::CONSTRUCTOR => "constructor",
        SymbolKind::ENUM => "enum",
        SymbolKind::INTERFACE => "interface",
        SymbolKind::FUNCTION => "function",
        SymbolKind::VARIABLE => "variable",
        SymbolKind::CONSTANT => "constant",
        SymbolKind::ENUM_MEMBER => "variant",
        SymbolKind::STRUCT => "struct",
        SymbolKind::TYPE_PARAMETER => "type parameter",
        // Such as an `impl` of Rust, and the values of JSON.
        _ => "symbol",
    }
}

pub(crate) fn symbols(answer: lsp_types::DocumentSymbolResponse) -> Vec<Symbol> {
    use lsp_types::{DocumentSymbol, DocumentSymbolResponse};
    fn put(all: &mut Vec<Symbol>, it: DocumentSymbol, inside: Option<&Symbol>) {
        let symbol = Symbol {
            name: it.name,
            kind: kind(it.kind),
            container: inside.map(|it| it.name.clone()),
            depth: inside.map_or(0, |it| it.depth + 1),
            path: None,
            at: position(it.selection_range.start),
        };
        all.push(symbol.clone());
        for child in it.children.into_iter().flatten() {
            put(all, child, Some(&symbol));
        }
    }
    let mut all = Vec::new();
    match answer {
        DocumentSymbolResponse::Nested(symbols) => {
            for symbol in symbols {
                put(&mut all, symbol, None);
            }
        }
        DocumentSymbolResponse::Flat(symbols) => {
            all.extend(symbols.into_iter().map(|it| Symbol {
                name: it.name,
                kind: kind(it.kind),
                container: it.container_name,
                depth: 0,
                path: None,
                at: position(it.location.range.start),
            }));
        }
    }
    all
}

/// Those of a whole project, each with its file.
pub(crate) fn found_symbols(
    cwd: &Path,
    found: Vec<lsp_types::SymbolInformation>,
) -> Vec<Symbol> {
    let found = found.into_iter().filter_map(|it| {
        let Ok(path) = it.location.uri.to_file_path() else {
            tracing::debug!(uri = %it.location.uri, "a symbol is in what is no file");
            return None;
        };
        Some(Symbol {
            name: it.name,
            kind: kind(it.kind),
            container: it.container_name.filter(|it| !it.is_empty()),
            depth: 0,
            path: Some(path_from(cwd, &path)),
            at: position(it.location.range.start),
        })
    });
    found.collect()
}

/// What the work is at after one more word of the server. It says the title only once.
pub(crate) fn work(
    before: Option<&ServerWork>,
    told: WorkDoneProgress,
) -> Option<ServerWork> {
    match told {
        WorkDoneProgress::Begin(it) => Some(ServerWork {
            title: it.title,
            message: it.message,
            percent: it.percentage,
        }),
        WorkDoneProgress::Report(it) => before.map(|before| ServerWork {
            title: before.title.clone(),
            message: it.message.or_else(|| before.message.clone()),
            percent: it.percentage.or(before.percent),
        }),
        WorkDoneProgress::End(_) => None,
    }
}

pub(crate) fn signatures(it: lsp_types::SignatureHelp) -> Option<Signatures> {
    let parameter = |it: lsp_types::ParameterInformation| Parameter {
        label: match it.label {
            lsp_types::ParameterLabel::Simple(text) => ParameterLabel::Text(text),
            lsp_types::ParameterLabel::LabelOffsets([start, end]) => {
                ParameterLabel::Range(start..end)
            }
        },
        documentation: it.documentation.map(markdown),
    };
    let items = it.signatures.into_iter().map(|it| Signature {
        label: it.label,
        documentation: it.documentation.map(markdown),
        parameters: it
            .parameters
            .unwrap_or_default()
            .into_iter()
            .map(parameter)
            .collect(),
        active_parameter: it.active_parameter,
    });
    let items: Vec<_> = items.collect();
    (!items.is_empty()).then_some(Signatures {
        items,
        active: it.active_signature,
        active_parameter: it.active_parameter,
    })
}

pub(crate) fn highlight(it: &lsp_types::DocumentHighlight) -> Highlight {
    Highlight {
        range: range(it.range),
        is_write: it.kind == Some(lsp_types::DocumentHighlightKind::WRITE),
    }
}

/// `None` for what is no action for the user to choose.
pub(crate) fn action(
    server: PluginId,
    it: lsp_types::CodeActionOrCommand,
) -> Option<CodeAction> {
    use lsp_types::CodeActionOrCommand;
    let item = ServerItem {
        server: server.0,
        item: kept(&it),
    };
    let (title, disabled) = match it {
        CodeActionOrCommand::Command(command) => (command.title, None),
        CodeActionOrCommand::CodeAction(action) => {
            (action.title, action.disabled.map(|it| it.reason))
        }
    };
    (!title.is_empty()).then_some(CodeAction {
        title,
        disabled,
        item,
    })
}

pub(crate) fn steps(
    cwd: &Path,
    server: PluginId,
    edit: Option<lsp_types::WorkspaceEdit>,
    command: Option<lsp_types::Command>,
) -> Result<ActionSteps, CopyError> {
    Ok(ActionSteps {
        edit: edit.map(|edit| files_edit(cwd, edit)).transpose()?,
        command: command.map(|command| ServerItem {
            server: server.0,
            item: kept(&command),
        }),
    })
}

pub(crate) fn rename_target(
    it: lsp_types::PrepareRenameResponse,
) -> Option<RenameTarget> {
    use lsp_types::PrepareRenameResponse;
    match it {
        PrepareRenameResponse::Range(place) => Some(RenameTarget {
            range: Some(range(place)),
            name: None,
        }),
        PrepareRenameResponse::RangeWithPlaceholder {
            range: place,
            placeholder,
        } => Some(RenameTarget {
            range: Some(range(place)),
            name: Some(placeholder),
        }),
        PrepareRenameResponse::DefaultBehavior { default_behavior } => {
            default_behavior.then(RenameTarget::default)
        }
    }
}

/// An error when a part of it is in what is no file: the rest alone would leave the code broken.
pub(crate) fn files_edit(
    cwd: &Path,
    edit: lsp_types::WorkspaceEdit,
) -> Result<FilesEdit, CopyError> {
    use lsp_types::{DocumentChangeOperation, DocumentChanges, TextDocumentEdit};
    let mut has_file_operations = false;
    let of_document = |it: TextDocumentEdit| {
        let edits = it.edits.into_iter().map(plain_edit).collect();
        (it.text_document.uri, it.text_document.version, edits)
    };
    let parts: Vec<(_, Option<i32>, Vec<_>)> =
        match (edit.document_changes, edit.changes) {
            (Some(DocumentChanges::Edits(all)), _) => {
                all.into_iter().map(of_document).collect()
            }
            (Some(DocumentChanges::Operations(all)), _) => {
                let edits = all.into_iter().filter_map(|it| match it {
                    DocumentChangeOperation::Edit(edit) => Some(of_document(edit)),
                    DocumentChangeOperation::Op(_) => {
                        has_file_operations = true;
                        None
                    }
                });
                edits.collect()
            }
            (None, Some(changes)) => {
                let all = changes.into_iter();
                all.map(|(uri, edits)| (uri, None, edits)).collect()
            }
            (None, None) => Vec::new(),
        };

    let mut files: Vec<EditOfFile> = Vec::new();
    for (uri, version, edits) in parts {
        let Ok(path) = uri.to_file_path() else {
            return Err(CopyError::Failed(BackendError::refused(format!(
                "It would change {uri}, which is not a file"
            ))));
        };
        let path = path_from(cwd, &path);
        let changes = edits.into_iter().map(change);
        // All ranges of one file are for the same text, also when they come in two parts.
        match files.iter_mut().find(|it| it.path == path) {
            Some(file) => file.changes.extend(changes),
            None => files.push(EditOfFile {
                path,
                revision: version.map(number),
                changes: changes.collect(),
            }),
        }
    }
    files.retain(|it| !it.changes.is_empty());
    // A map has no order, and what the user is told of has to have one.
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(FilesEdit {
        files,
        has_file_operations,
    })
}

pub(crate) fn hint(it: lsp_types::InlayHint) -> Hint {
    use lsp_types::{InlayHintKind, InlayHintLabel};
    Hint {
        at: position(it.position),
        label: match it.label {
            InlayHintLabel::String(text) => text,
            InlayHintLabel::LabelParts(parts) => {
                parts.into_iter().map(|part| part.value).collect()
            }
        },
        is_parameter: it.kind == Some(InlayHintKind::PARAMETER),
        has_space_before: it.padding_left == Some(true),
        has_space_after: it.padding_right == Some(true),
    }
}

/// The edits of a list where some can have a note of the server.
pub(crate) fn plain_edit(
    edit: lsp_types::OneOf<lsp_types::TextEdit, lsp_types::AnnotatedTextEdit>,
) -> lsp_types::TextEdit {
    match edit {
        lsp_types::OneOf::Left(edit) => edit,
        lsp_types::OneOf::Right(annotated) => annotated.text_edit,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const SERVER: PluginId = PluginId(7);

    fn at(line: u32, column: u32) -> Utf16Position {
        Utf16Position { line, column }
    }

    #[test]
    fn a_completion_keeps_what_the_server_needs_later() {
        let sent = json!({
            "label": "HashMap",
            "labelDetails": {
                "detail": " (use std::collections::HashMap)",
                "description": "HashMap<K, V>",
            },
            "insertTextFormat": 2,
            "textEdit": {
                "newText": "HashMap$0",
                "insert": { "start": { "line": 1, "character": 2 },
                    "end": { "line": 1, "character": 4 } },
                "replace": { "start": { "line": 1, "character": 2 },
                    "end": { "line": 1, "character": 9 } },
            },
            "documentation": "*plain*",
            "tags": [1],
            "data": { "imports": [1] },
        });
        let items: Vec<lsp_types::CompletionItem> =
            serde_json::from_value(json!([sent])).unwrap();
        let answer = lsp_types::CompletionResponse::Array(items);
        let all = completions(SERVER, answer);
        let it = &all.items[0];
        assert_eq!(it.label, "HashMap (use std::collections::HashMap)");
        assert_eq!(it.filter.as_deref(), Some("HashMap"));
        assert_eq!(it.detail.as_deref(), Some("HashMap<K, V>"));
        assert_eq!(it.range, Some(at(1, 2)..at(1, 4)));
        assert_eq!(it.documentation.as_deref(), Some("\\*plain\\*"));
        assert!(it.is_snippet && it.is_deprecated && !all.is_incomplete);
        assert_eq!((it.additional.as_ref(), it.item.server), (None, 7));
        assert_eq!(it.item.item["data"], json!({ "imports": [1] }));
    }

    #[test]
    fn symbols_come_with_what_they_are_in() {
        let place = |line: u32| {
            let at = json!({ "line": line, "character": 4 });
            json!({ "start": at, "end": at })
        };
        let nested = json!([{
            "name": "Shop", "kind": 23, "range": place(0), "selectionRange": place(1),
            "children": [
                { "name": "open", "kind": 6, "range": place(2), "selectionRange": place(3) },
            ],
        }]);
        let all = symbols(serde_json::from_value(nested).unwrap());
        let told: Vec<_> = all
            .iter()
            .map(|it| (it.name.as_str(), it.kind, it.depth, it.at.line))
            .collect();
        assert_eq!(told, [("Shop", "struct", 0, 1), ("open", "method", 1, 3)]);
        assert_eq!(all[1].container.as_deref(), Some("Shop"));

        let found = json!([
            { "name": "a", "kind": 12, "containerName": "",
                "location": { "uri": "file:///w/src/a.rs", "range": place(7) } },
            { "name": "b", "kind": 12,
                "location": { "uri": "untitled:b", "range": place(7) } },
        ]);
        let all =
            found_symbols(Path::new("/w"), serde_json::from_value(found).unwrap());
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].path.as_deref(), Some("src/a.rs"));
        assert_eq!(all[0].container, None);
    }

    #[test]
    fn a_work_keeps_what_the_server_does_not_say_again() {
        let told =
            |value| serde_json::from_value::<WorkDoneProgress>(value).unwrap();
        let first = json!({ "kind": "begin", "title": "Indexing", "percentage": 0 });
        let begun = work(None, told(first)).unwrap();
        let report = json!({ "kind": "report", "message": "1/2 (core)" });
        let at = work(Some(&begun), told(report.clone())).unwrap();
        assert_eq!(at.title, "Indexing");
        assert_eq!(
            (at.message.as_deref(), at.percent),
            (Some("1/2 (core)"), Some(0))
        );
        assert_eq!(work(Some(&at), told(json!({ "kind": "end" }))), None);
        assert_eq!(work(None, told(report)), None, "of one that has not begun");
    }

    #[test]
    fn an_edit_says_the_files_and_what_cannot_be_done() {
        let edit = |value| {
            let edit = serde_json::from_value(value).unwrap();
            files_edit(Path::new("/w"), edit)
        };
        let change = |character: u32| {
            let place = json!({ "line": 0, "character": character });
            json!({ "range": { "start": place, "end": place }, "newText": "x" })
        };
        let of = |name: &str, version: Value, character| {
            json!({
                "textDocument": { "uri": format!("file://{name}"), "version": version },
                "edits": [change(character)],
            })
        };
        let all = edit(json!({ "documentChanges": [
            of("/w/b.rs", json!(3), 1),
            of("/lib/a.rs", Value::Null, 2),
            of("/w/b.rs", json!(3), 4),
        ]}))
        .unwrap();
        let told: Vec<_> = all
            .files
            .iter()
            .map(|it| (it.path.as_str(), it.revision, it.changes.len()))
            .collect();
        assert_eq!(told, [("/lib/a.rs", None, 1), ("b.rs", Some(3), 2)]);
        assert!(!all.has_file_operations);

        let with_new = edit(json!({ "documentChanges": [
            { "kind": "create", "uri": "file:///w/new.rs" },
        ]}));
        assert!(with_new.unwrap().has_file_operations);
        let elsewhere = json!({ "changes": { "untitled:one": [change(0)] } });
        assert!(matches!(edit(elsewhere), Err(CopyError::Failed(_))));
    }
}
