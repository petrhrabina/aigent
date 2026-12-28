//! Tables.

use floem::{
    AnyView, IntoView, ParentView, accesskit,
    reactive::SignalGet,
    taffy::{
        AlignItems, Line,
        prelude::{auto, line, span},
    },
    text::Alignment,
    views::{Decorators, Empty, Scroll, Stack},
};
use markdown::{Block, Table};

use crate::{
    ctx::{Ctx, Env},
    inline::flatten_text,
    layout::table_grid,
    styled::{TextKind, boxed, text_alignment, text_view},
};

/// Width at which the text of a table cell wraps.
const TABLE_CELL_MAX_WIDTH: f32 = 480.0;

/// A table. `blocks_view` shows the content of a cell that is more than text.
pub(crate) fn table_view(
    ctx: &Ctx,
    env: &Env,
    table: &Table,
    blocks_view: impl Fn(&Env, &[Block]) -> AnyView,
) -> AnyView {
    let theme = ctx.theme;
    let grid = table_grid(table);
    let columns = grid.columns();
    let cells: Vec<AnyView> = grid
        .cells
        .iter()
        .map(|placed| {
            let align = placed
                .cell
                .map(|cell| cell.alignment)
                .filter(|alignment| *alignment != markdown::Alignment::None)
                .or_else(|| grid.alignments.get(placed.column).copied())
                .and_then(text_alignment);
            let header = placed.header;
            let is_strong = header || placed.footer;
            let kind = if is_strong {
                TextKind::TableHeader
            } else {
                TextKind::TableCell(env.tone)
            };
            let content = match placed.cell {
                Some(cell) if !cell.blocks.is_empty() => {
                    let env = Env {
                        align,
                        ..env.clone()
                    };
                    blocks_view(&env, &cell.blocks)
                }
                Some(cell) => text_view(
                    ctx,
                    flatten_text(&cell.content, &env.footnotes),
                    kind,
                    align,
                    true,
                ),
                None => Empty::new().into_any(),
            };
            let (row, column) = (placed.row, placed.column);
            let (rows, columns) = (placed.row_span, placed.col_span);
            boxed(content)
                .style(move |s| {
                    let theme = theme.get();
                    let theme = &theme.theme;
                    s.grid_row(lines(row, rows))
                        .grid_column(lines(column, columns))
                        .padding_horiz(theme.box_padding)
                        .padding_vert((theme.box_padding * 0.5).round())
                        .max_width(TABLE_CELL_MAX_WIDTH * columns as f32)
                        .border_right(1.0)
                        .border_bottom(1.0)
                        .border_color(theme.table_border)
                        .apply_if(is_strong, |s| {
                            s.background(theme.table_header_background)
                        })
                })
                .semantics(move |node| {
                    node.set_role(if header {
                        accesskit::Role::ColumnHeader
                    } else {
                        accesskit::Role::Cell
                    });
                    if columns > 1 {
                        node.set_column_span(columns);
                    }
                    if rows > 1 {
                        node.set_row_span(rows);
                    }
                })
                .debug_name("MarkdownTableCell")
                .into_any()
        })
        .collect();
    let grid_view = Stack::new()
        .children(cells)
        .style(move |s| {
            let theme = theme.get();
            s.grid()
                .grid_template_columns(
                    (0..columns).map(|_| auto()).collect::<Vec<_>>(),
                )
                .border_left(1.0)
                .border_top(1.0)
                .border_color(theme.theme.table_border)
        })
        .accessible_role(accesskit::Role::Table)
        .debug_name("MarkdownTable");
    let align = env.align;
    // Wider than the view: the table scrolls horizontally on its own.
    Scroll::new(grid_view)
        .scroll_style(|s| s.propagate_pointer_wheel(true))
        .style(move |s| {
            let s = s.max_width_full().min_width(0.0);
            match align {
                Some(Alignment::Center) => s.align_self(AlignItems::CENTER),
                Some(Alignment::End) => s.align_self(AlignItems::FLEX_END),
                _ => s,
            }
        })
        .debug_name("MarkdownTableScroll")
        .into_any()
}

/// The place in a grid of `count` rows or columns from the one at `index`.
fn lines(index: usize, count: usize) -> Line<floem::taffy::GridPlacement> {
    // The layout counts in 16 bits; a longer table goes on without places.
    match (i16::try_from(index + 1), u16::try_from(count)) {
        (Ok(first), Ok(count)) => Line {
            start: line(first),
            end: span(count),
        },
        _ => Line::default(),
    }
}
