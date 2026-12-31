//! What a language server has said of itself as it started, for the app to know what to ask it.

use crate::answers::Abilities;
use lsp_types::{
    OneOf, ServerCapabilities,
    request::Request,
    request::{
        CodeActionRequest, Completion, DocumentHighlightRequest,
        DocumentSymbolRequest, Formatting, GotoDefinition, GotoImplementation,
        GotoTypeDefinition, HoverRequest, InlayHintRequest, RangeFormatting,
        References, Rename, SemanticTokensFullRequest, SignatureHelpRequest,
        WorkspaceSymbolRequest,
    },
};

/// `answers` says whether the server answers a method.
pub(crate) fn abilities(
    server: &ServerCapabilities,
    mut answers: impl FnMut(&str) -> bool,
) -> Abilities {
    let completion = server.completion_provider.as_ref();
    let signature = server.signature_help_provider.as_ref();
    // Those that count only while the help is shown come after the others.
    let signature_triggers = signature.into_iter().flat_map(|it| {
        let first = it.trigger_characters.iter().flatten();
        first.chain(it.retrigger_characters.iter().flatten())
    });
    Abilities {
        completes: answers(Completion::METHOD),
        resolves_completions: completion
            .is_some_and(|it| it.resolve_provider == Some(true)),
        completion_triggers: completion
            .and_then(|it| it.trigger_characters.clone())
            .unwrap_or_default(),
        signature_triggers: signature_triggers.cloned().collect(),
        explains_calls: answers(SignatureHelpRequest::METHOD),
        hovers: answers(HoverRequest::METHOD),
        defines: answers(GotoDefinition::METHOD),
        highlights: answers(DocumentHighlightRequest::METHOD),
        acts: answers(CodeActionRequest::METHOD),
        renames: answers(Rename::METHOD),
        prepares_rename: matches!(
            &server.rename_provider,
            Some(OneOf::Right(options)) if options.prepare_provider == Some(true)
        ),
        hints: answers(InlayHintRequest::METHOD),
        colours: answers(SemanticTokensFullRequest::METHOD),
        finds_references: answers(References::METHOD),
        finds_implementations: answers(GotoImplementation::METHOD),
        finds_types: answers(GotoTypeDefinition::METHOD),
        lists_symbols: answers(DocumentSymbolRequest::METHOD),
        finds_symbols: answers(WorkspaceSymbolRequest::METHOD),
        formats: answers(Formatting::METHOD),
        formats_ranges: answers(RangeFormatting::METHOD),
    }
}

/// What any of the two can be asked for.
pub(crate) fn both(a: Abilities, b: &Abilities) -> Abilities {
    let joined = |mut a: Vec<String>, b: &[String]| {
        a.extend(
            b.iter()
                .filter(|it| !a.contains(it))
                .cloned()
                .collect::<Vec<_>>(),
        );
        a
    };
    Abilities {
        completes: a.completes || b.completes,
        resolves_completions: a.resolves_completions || b.resolves_completions,
        completion_triggers: joined(a.completion_triggers, &b.completion_triggers),
        signature_triggers: joined(a.signature_triggers, &b.signature_triggers),
        explains_calls: a.explains_calls || b.explains_calls,
        hovers: a.hovers || b.hovers,
        defines: a.defines || b.defines,
        highlights: a.highlights || b.highlights,
        acts: a.acts || b.acts,
        renames: a.renames || b.renames,
        prepares_rename: a.prepares_rename || b.prepares_rename,
        hints: a.hints || b.hints,
        colours: a.colours || b.colours,
        finds_references: a.finds_references || b.finds_references,
        finds_implementations: a.finds_implementations || b.finds_implementations,
        finds_types: a.finds_types || b.finds_types,
        lists_symbols: a.lists_symbols || b.lists_symbols,
        finds_symbols: a.finds_symbols || b.finds_symbols,
        formats: a.formats || b.formats,
        formats_ranges: a.formats_ranges || b.formats_ranges,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_server_is_asked_for_what_it_has_said() {
        let server: ServerCapabilities = serde_json::from_value(json!({
            "completionProvider": { "triggerCharacters": [":", "."] },
            "signatureHelpProvider": {
                "triggerCharacters": ["("],
                "retriggerCharacters": [","],
            },
            "renameProvider": { "prepareProvider": true },
        }))
        .unwrap();
        let one = abilities(&server, |method| method == Rename::METHOD);
        assert_eq!(one.signature_triggers, ["(", ","]);
        assert!(one.renames && one.prepares_rename && !one.hovers);

        let other = Abilities {
            hovers: true,
            completion_triggers: vec![".".into(), "<".into()],
            ..Abilities::default()
        };
        let all = both(one, &other);
        assert!(all.renames && all.hovers && !all.acts);
        assert_eq!(all.completion_triggers, [":", ".", "<"]);
    }
}
