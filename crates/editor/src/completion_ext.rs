//! What the completion lists do with an editor and its document. The lists themselves are in
//! the `completion` crate, below the editor.

use ::completion::{
    CompletionData, completion_lens_text,
    inline_completion::{InlineCompletionData, InlineCompletionItem},
};
use floem::{
    reactive::{SignalGet, SignalWith},
    views::editor::text::Document,
};
use language::{buffer::rope_text::RopeText, selection::Selection};
use lsp_types::InsertTextFormat;

use super::EditorData;
use crate::doc::Doc;
use settings::LapceConfig;

pub trait CompletionDataExt {
    /// Update the completion lens of the document with the active completion item.  
    fn update_document_completion(
        &self,
        editor_data: &EditorData,
        cursor_offset: usize,
    );
}

impl CompletionDataExt for CompletionData {
    /// Update the completion lens of the document with the active completion item.  
    fn update_document_completion(
        &self,
        editor_data: &EditorData,
        cursor_offset: usize,
    ) {
        let doc = editor_data.doc();

        if !doc.content.with_untracked(|content| content.is_file()) {
            return;
        }

        let config = self.config.get_untracked();

        if !config.editor.enable_completion_lens {
            doc.clear_completion_lens();
            return;
        }

        let completion_lens = completion_lens_text(
            doc.rope_text(),
            cursor_offset,
            self,
            doc.completion_lens().as_deref(),
        );
        match completion_lens {
            Some(Some(lens)) => {
                let offset = self.offset + self.input.len();
                // TODO: will need to be adjusted to use visual line.
                //   Could just store the offset in doc.
                let (line, col) = editor_data.editor.offset_to_line_col(offset);

                doc.set_completion_lens(lens, line, col);
            }
            // Unchanged
            Some(None) => {}
            None => {
                doc.clear_completion_lens();
            }
        }
    }
}

pub trait InlineCompletionItemExt {
    fn apply(&self, editor: &EditorData) -> anyhow::Result<()>;
}

impl InlineCompletionItemExt for InlineCompletionItem {
    fn apply(&self, editor: &EditorData) -> anyhow::Result<()> {
        let text_format = self
            .insert_text_format
            .unwrap_or(InsertTextFormat::PLAIN_TEXT);

        let affinity = editor.cursor().with_untracked(|c| c.affinity());
        let selection =
            Selection::region(self.range.start, self.range.end, affinity);

        match text_format {
            InsertTextFormat::PLAIN_TEXT => editor.do_edit(
                &selection,
                &[(selection.clone(), self.insert_text.as_str())],
            ),
            InsertTextFormat::SNIPPET => {
                editor.completion_apply_snippet(
                    &self.insert_text,
                    &selection,
                    Vec::new(),
                    self.range.start,
                )?;
            }
            _ => {
                // We don't know how to support this text format
            }
        }

        Ok(())
    }
}

pub trait InlineCompletionDataExt {
    /// Has `doc`, the file that the items are for, show what it lacks of the active one.
    fn show(&self, config: &LapceConfig, doc: &Doc);
}

impl InlineCompletionDataExt for InlineCompletionData {
    /// Has `doc`, the file that the items are for, show what it lacks of the active one.
    fn show(&self, config: &LapceConfig, doc: &Doc) {
        let missing = self
            .current_item()
            .filter(|_| config.editor.enable_inline_completion)
            .and_then(|item| {
                doc.buffer.with_untracked(|buffer| {
                    let (text, offset) = item.missing(buffer.text())?;
                    let (line, col) = buffer.offset_to_line_col(offset);
                    Some((text, line, col))
                })
            });
        match missing {
            Some((text, line, col)) => doc.set_inline_completion(text, line, col),
            None => doc.clear_inline_completion(),
        }
    }
}
