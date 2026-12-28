//! Folder trees.

use floem::{
    AnyView, IntoView, ParentView, accesskit,
    reactive::SignalGet,
    taffy::prelude::auto,
    views::{Decorators, Empty, Scroll, Stack, Svg},
};
use markdown::{Tree, TreeNode};

use crate::{
    code::code_box,
    ctx::{Ctx, Env},
    inline::{InlineText, flatten_text},
    styled::{TextKind, boxed, text_view},
};

const FOLDER_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1.5 3.5h4.6l1.5 1.8h6.9v7.7h-13z"/></svg>"#;
const FILE_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M3.5 1.5h6l3 3v10h-9z" fill="none" stroke="black" stroke-width="1.2" stroke-linejoin="round"/></svg>"#;

/// Indentation of one folder in ems.
const INDENT: f32 = 1.3;

/// Width at which a note wraps, in ems.
const NOTE_MAX_WIDTH: f32 = 34.0;

/// A tree as rows of names, with the notes in a column of their own.
pub(crate) fn tree_view(ctx: &Ctx, env: &Env, tree: &Tree) -> AnyView {
    let mut cells = Vec::new();
    push_rows(ctx, env, &tree.root, 0, &mut cells);
    let theme = ctx.theme;
    let grid = Stack::new().children(cells).style(move |s| {
        let theme = theme.get();
        s.grid()
            .grid_template_columns(vec![auto(), auto()])
            .column_gap(theme.theme.font_size * 2.0)
            .padding_horiz(theme.theme.box_padding)
            .flex_shrink(0.0)
    });
    let rows = Scroll::new(grid)
        .scroll_style(|s| s.propagate_pointer_wheel(true))
        .style(|s| s.width_full().min_width(0.0));
    Stack::vertical()
        .children((rows,))
        .style(move |s| code_box(s, &theme.get().theme))
        .accessible_role(accesskit::Role::Tree)
        .debug_name("MarkdownTree")
        .into_any()
}

fn push_rows(
    ctx: &Ctx,
    env: &Env,
    node: &TreeNode,
    depth: usize,
    cells: &mut Vec<AnyView>,
) {
    let theme = ctx.theme;
    let mut row: Vec<AnyView> = (0..depth)
        .map(|_| {
            // The line down from the folder this is in.
            Empty::new()
                .style(move |s| {
                    let theme = theme.get();
                    let theme = &theme.theme;
                    s.width(theme.font_size * INDENT - 1.0)
                        .margin_left(theme.font_size * 0.5)
                        .margin_right(-theme.font_size * 0.5)
                        .flex_shrink(0.0)
                        .border_left(1.0)
                        .border_color(theme.rule)
                })
                .into_any()
        })
        .collect();
    let is_folder = node.children.is_some();
    let icon =
        Svg::new(if is_folder { FOLDER_SVG } else { FILE_SVG }).style(move |s| {
            let theme = theme.get();
            let size = theme.theme.font_size.round();
            s.size(size, size)
                .flex_shrink(0.0)
                .color(theme.theme.dim_text)
        });
    let name = text_view(
        ctx,
        InlineText::plain(node.name.clone()),
        TextKind::Code,
        None,
        false,
    );
    row.push(
        Stack::horizontal()
            .children((icon, name))
            .style(move |s| {
                let theme = theme.get();
                let line = theme.theme.font_size * theme.theme.line_height;
                s.flex_row().items_center().gap(6.0).height(line)
            })
            .into_any(),
    );
    let label = node.name.clone();
    cells.push(
        Stack::horizontal()
            .children(row)
            .style(|s| s.flex_row().items_stretch())
            .semantics(move |node| {
                node.set_role(accesskit::Role::TreeItem);
                node.set_label(label.as_str());
                node.set_level(depth + 1);
            })
            .debug_name("MarkdownTreeName")
            .into_any(),
    );
    let note = if node.note.is_empty() {
        Empty::new().into_any()
    } else {
        boxed(text_view(
            ctx,
            flatten_text(&node.note, &env.footnotes),
            TextKind::Note,
            None,
            true,
        ))
        .style(move |s| s.max_width(theme.get().theme.font_size * NOTE_MAX_WIDTH))
        .debug_name("MarkdownTreeNote")
        .into_any()
    };
    cells.push(note);
    // The depth is bounded where the page is made.
    for child in node.children.iter().flatten() {
        push_rows(ctx, env, child, depth + 1, cells);
    }
}
