//! Front matter as a table of its keys and values.

use markdown::{
    CodeBlock, Inline, Metadata, MetadataKind, MetadataValue, Table, TableCell,
    TableRow, {Alignment, Block, BlockKind},
};

/// The table that shows `metadata`, or `None` when its entries are not known.
pub(crate) fn front_matter_table(metadata: &Metadata) -> Option<Table> {
    if metadata.entries.is_empty() {
        return None;
    }
    let language = match metadata.kind {
        MetadataKind::Yaml => "yaml",
        MetadataKind::Toml => "toml",
    };
    let rows = metadata
        .entries
        .iter()
        .map(|entry| {
            let key = TableCell {
                content: vec![Inline::Text(entry.key.clone())],
                header: true,
                ..TableCell::default()
            };
            let value = match &entry.value {
                MetadataValue::Text(text) => TableCell {
                    content: vec![Inline::Text(text.clone())],
                    ..TableCell::default()
                },
                MetadataValue::Code(code) => TableCell {
                    content: vec![Inline::Code(code.clone())],
                    ..TableCell::default()
                },
                MetadataValue::Nested(source) => TableCell {
                    blocks: vec![Block {
                        kind: BlockKind::CodeBlock(CodeBlock {
                            fenced: true,
                            language: Some(language.to_string()),
                            file_name: None,
                            highlighted: Vec::new(),
                            attributes: String::new(),
                            text: source.clone(),
                        }),
                        span: Default::default(),
                    }],
                    ..TableCell::default()
                },
            };
            TableRow {
                cells: vec![key, value],
                ..TableRow::default()
            }
        })
        .collect();
    Some(Table {
        alignments: vec![Alignment::None; 2],
        header: TableRow::default(),
        rows,
        footer: Vec::new(),
    })
}
