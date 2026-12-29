//! What the servers say, in the types that the editor of the kit takes. The backend and the kit have
//! two versions of the types of the protocol, and only this file knows those of the kit.
//!
//! A server counts a column in units of UTF-16, the kit in characters. A place inside of the document
//! is therefore turned into bytes first, by the text it speaks of.

use std::ops::Range;

use domain::{
    Definition, Highlight, Hint, Hover, ParameterLabel, RenameTarget, Signatures,
    Utf16Position,
};
use gpui_kit::component::input::Position;
use gpui_kit::component::{Rope, RopeExt};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

use crate::edits::offset_at;

/// The place of a byte as a server counts it.
pub(crate) fn utf16(text: &Rope, offset: usize) -> Utf16Position {
    let offset = text.floor_char_boundary(offset.min(text.len()));
    let line = text.offset_to_point(offset).row;
    let before = text.slice(text.line_start_offset(line)..offset);
    let units: usize = before.chars().map(char::len_utf16).sum();
    let small = |number| u32::try_from(number).unwrap_or(u32::MAX);
    Utf16Position {
        line: small(line),
        column: small(units),
    }
}

pub(crate) fn utf16_range(
    text: &Rope,
    range: &Range<usize>,
) -> Range<Utf16Position> {
    utf16(text, range.start)..utf16(text, range.end)
}

/// A server can name the two ends the wrong way round.
pub(crate) fn bytes(text: &Rope, range: &Range<Utf16Position>) -> Range<usize> {
    let (a, b) = (offset_at(text, range.start), offset_at(text, range.end));
    a.min(b)..a.max(b)
}

pub(crate) fn kit_range(text: &Rope, range: &Range<usize>) -> lsp_types::Range {
    let position = |offset| text.offset_to_position(offset);
    lsp_types::Range::new(position(range.start), position(range.end))
}

fn moved(text: &Rope, range: &Range<Utf16Position>) -> lsp_types::Range {
    kit_range(text, &bytes(text, range))
}

pub(crate) fn markdown(value: String) -> lsp_types::MarkupContent {
    lsp_types::MarkupContent {
        kind: lsp_types::MarkupKind::Markdown,
        value,
    }
}

pub(crate) fn hover(text: &Rope, it: Hover) -> lsp_types::Hover {
    lsp_types::Hover {
        contents: lsp_types::HoverContents::Markup(markdown(it.markdown)),
        range: it.range.map(|range| moved(text, &range)),
    }
}

/// Only our own handler reads the address of the target, so it is no URI of a file: the kit's type
/// refuses those with a bracket in the name, as `[id].tsx` has.
const TARGET: &str = "aigent:";

pub(crate) fn definition(
    text: &Rope,
    it: &Definition,
) -> Option<lsp_types::LocationLink> {
    let path = utf8_percent_encode(&it.path, NON_ALPHANUMERIC);
    let target_uri = format!("{TARGET}{path}").parse();
    let target_uri = target_uri
        .inspect_err(|error| {
            tracing::error!(%error, "a definition cannot be given to the editor");
        })
        .ok()?;
    // The text of the target is not known here, so its places stay as the server counts them.
    let raw = |at: Utf16Position| Position::new(at.line, at.column);
    let target = lsp_types::Range::new(raw(it.range.start), raw(it.range.end));
    Some(lsp_types::LocationLink {
        origin_selection_range: it.origin.as_ref().map(|it| moved(text, it)),
        target_uri,
        target_range: target,
        target_selection_range: target,
    })
}

/// The path and the place that [`definition`] has given to the editor.
pub(crate) fn target(
    it: &lsp_types::ShowDocumentParams,
) -> Option<(String, Utf16Position)> {
    let path = it.uri.as_str().strip_prefix(TARGET)?;
    let path = percent_decode_str(path).decode_utf8();
    let path = path
        .inspect_err(|error| {
            tracing::error!(%error, "a definition has no path");
        })
        .ok()?;
    let start = it.selection.unwrap_or_default().start;
    let at = Utf16Position {
        line: start.line,
        column: start.character,
    };
    Some((path.into_owned(), at))
}

pub(crate) fn signatures(it: Signatures) -> lsp_types::SignatureHelp {
    let documentation = |it: Option<String>| {
        it.map(|it| lsp_types::Documentation::MarkupContent(markdown(it)))
    };
    let parameter = |it: domain::Parameter| lsp_types::ParameterInformation {
        label: match it.label {
            ParameterLabel::Text(text) => lsp_types::ParameterLabel::Simple(text),
            // The kit counts these in UTF-16 too.
            ParameterLabel::Range(range) => {
                lsp_types::ParameterLabel::LabelOffsets([range.start, range.end])
            }
        },
        documentation: documentation(it.documentation),
    };
    let signatures =
        it.items
            .into_iter()
            .map(|it| lsp_types::SignatureInformation {
                label: it.label,
                documentation: documentation(it.documentation),
                parameters: Some(it.parameters.into_iter().map(parameter).collect()),
                active_parameter: it.active_parameter,
            });
    lsp_types::SignatureHelp {
        signatures: signatures.collect(),
        active_signature: it.active,
        active_parameter: it.active_parameter,
    }
}

pub(crate) fn highlight(
    text: &Rope,
    it: &Highlight,
) -> lsp_types::DocumentHighlight {
    use lsp_types::DocumentHighlightKind;
    lsp_types::DocumentHighlight {
        range: moved(text, &it.range),
        kind: Some(match it.is_write {
            true => DocumentHighlightKind::WRITE,
            false => DocumentHighlightKind::READ,
        }),
    }
}

pub(crate) fn rename_target(
    text: &Rope,
    it: RenameTarget,
) -> lsp_types::PrepareRenameResponse {
    use lsp_types::PrepareRenameResponse;
    match (it.range, it.name) {
        (Some(range), Some(placeholder)) => {
            PrepareRenameResponse::RangeWithPlaceholder {
                range: moved(text, &range),
                placeholder,
            }
        }
        (Some(range), None) => PrepareRenameResponse::Range(moved(text, &range)),
        (None, _) => PrepareRenameResponse::DefaultBehavior {
            default_behavior: true,
        },
    }
}

pub(crate) fn hint(text: &Rope, it: Hint) -> lsp_types::InlayHint {
    lsp_types::InlayHint {
        position: text.offset_to_position(offset_at(text, it.at)),
        label: lsp_types::InlayHintLabel::String(it.label),
        // The kit draws the caret by it: before all but the names of arguments.
        kind: Some(match it.is_parameter {
            true => lsp_types::InlayHintKind::PARAMETER,
            false => lsp_types::InlayHintKind::TYPE,
        }),
        text_edits: None,
        tooltip: None,
        padding_left: Some(it.has_space_before),
        padding_right: Some(it.has_space_after),
        data: None,
    }
}

/// The name in the theme for a kind of a token by the protocol, or by `rust-analyzer`. `None` for
/// what the grammar knows as well, such as keywords and strings.
pub(crate) fn colour_of(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "type" | "class" | "struct" | "interface" | "typeParameter"
        | "typeAlias" | "builtinType" | "union" | "selfTypeKeyword" => "type",
        "enum" => "enum",
        "enumMember" => "variant",
        "function" | "method" | "member" | "macro" | "procMacro" => "function",
        "property" => "property",
        "parameter" | "variable" => "variable",
        "const" | "static" | "constParameter" => "constant",
        "decorator" | "attribute" | "derive" | "deriveHelper"
        | "builtinAttribute" => "attribute",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_goes_from_the_units_of_a_server_to_the_characters_of_the_kit() {
        let text = Rope::from("a\r\n😀é = b;\n");
        let place = |line, column| Utf16Position { line, column };
        // The smile is two units and one character.
        let range = place(1, 6)..place(1, 7);
        assert_eq!(text.slice(bytes(&text, &range)).to_string(), "b");
        let kit = moved(&text, &range);
        assert_eq!(kit.start, Position::new(1, 5));
        assert_eq!(
            utf16(&text, text.position_to_offset(&kit.start)),
            place(1, 6)
        );
        // The wrong way round, and out of the text.
        assert_eq!(
            bytes(&text, &(place(1, 7)..place(1, 6))),
            bytes(&text, &range)
        );
        assert_eq!(utf16(&text, 999), place(2, 0));
    }

    #[test]
    fn the_target_of_a_definition_is_read_back() {
        let text = Rope::from("use a;");
        for path in ["src/[id]/ě b%.tsx", "/lib/core/a.rs"] {
            let at = Utf16Position { line: 3, column: 9 };
            let link = definition(
                &text,
                &Definition {
                    path: path.to_string(),
                    range: at..at,
                    origin: None,
                },
            );
            let link = link.unwrap();
            let shown = lsp_types::ShowDocumentParams {
                uri: link.target_uri,
                external: None,
                take_focus: None,
                selection: Some(link.target_selection_range),
            };
            assert_eq!(target(&shown), Some((path.to_string(), at)));
        }
    }
}

/// What holds for each text and each place in it.
#[cfg(test)]
mod properties {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn each_place_is_the_same_for_the_server_and_for_the_kit(
            text in "[ab\né😀\u{301}]{0,40}",
        ) {
            let rope = Rope::from(&*text);
            let ends = text.char_indices().map(|(at, _)| at).chain([text.len()]);
            for at in ends {
                let told = utf16(&rope, at);
                prop_assert_eq!(offset_at(&rope, told), at);
                let kit = kit_range(&rope, &(at..at)).start;
                prop_assert_eq!(rope.position_to_offset(&kit), at);
                prop_assert_eq!(kit.line, told.line);
                prop_assert!(kit.character <= told.column);
            }
        }

        #[test]
        fn a_place_of_a_server_never_cuts_a_character(
            text in "[ab\r\né😀]{0,40}",
            line in 0..50u32,
            column in 0..50u32,
        ) {
            let rope = Rope::from(&*text);
            let at = offset_at(&rope, Utf16Position { line, column });
            prop_assert!(text.is_char_boundary(at));
        }
    }
}
