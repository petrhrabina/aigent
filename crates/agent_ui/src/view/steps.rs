//! The rows that stand for more entries: the steps of a finished turn, and neighbouring reads.

use acp::ToolKind;
use floem::{
    AnyView, IntoView, ParentView,
    accesskit::Role,
    reactive::{Memo, SignalGet, SignalWith},
    views::{Button, Decorators, Label, Stack},
};

use super::{
    context::Cx,
    icons,
    parts::{ButtonKind, Does, button_style, chevron, folds, icon, icon_button},
    tool_call::{tool_call_view, tool_mark},
};
use crate::{transcript::ToolCallEntry, turns::RowId};

fn counted(count: usize, one: &str, more: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {more}")
    }
}

/// `› N steps`, which opens and closes them, and what copies all the agent has said in the turn.
pub(crate) fn steps_view(
    id: RowId,
    steps: usize,
    is_open: bool,
    cx: &Cx,
) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let thread = cx.data.active.get_untracked();
    let name = counted(steps, "step", "steps");
    let text = Label::new(name.clone());
    let toggled = thread.clone();
    let line_theme = theme.clone();
    let line = Button::new()
        .children((chevron(move || is_open, &theme), text))
        .semantics(move |node| {
            node.set_label(name.clone());
            node.set_expanded(is_open);
        })
        .does(move || folds(is_open, "the steps"), &theme)
        .on_click(move |_| toggled.toggle_row(id))
        .style(move |s| {
            let theme = line_theme();
            button_style(s, &theme, ButtonKind::Ghost, false)
                .flex_row()
                .items_center()
                .flex_grow(1.0)
                .gap(6.0)
                .padding_horiz(0.0)
                .padding_vert(2.0)
                .color(theme.dim_text)
        });
    let mut views = vec![line.into_any()];
    if let RowId::Steps(turn) = id
        && !cx.is_nested
    {
        let copy = cx.copy.clone();
        let copy =
            icon_button(icons::COPY, "Copy Whole Answer", &theme, move || {
                copy(&thread.answer_of(turn))
            });
        views.push(copy.into_any());
    }
    Stack::horizontal()
        .children(views)
        .style(|s| s.flex_row().items_center().width_full().gap(6.0))
}

/// What a group is called: `Read 2 files, 3 searches`.
fn group_name(kinds: impl Iterator<Item = ToolKind>) -> String {
    let (mut files, mut searches, mut pages) = (0, 0, 0);
    for kind in kinds {
        match kind {
            ToolKind::Read => files += 1,
            ToolKind::Fetch => pages += 1,
            _ => searches += 1,
        }
    }
    let parts = [
        (files, "file read", "files read"),
        (searches, "search", "searches"),
        (pages, "page fetched", "pages fetched"),
    ];
    let parts = parts.into_iter().filter(|(count, ..)| *count > 0);
    let parts: Vec<_> = parts
        .map(|(count, one, more)| counted(count, one, more))
        .collect();
    parts.join(", ")
}

/// Reads and searches on one line, which opens to a line of each. One alone is its own line.
pub(crate) fn group_view(
    id: RowId,
    tools: Vec<ToolCallEntry>,
    is_open: bool,
    cx: &Cx,
) -> AnyView {
    if let [tool] = &tools[..] {
        return tool_call_view(tool.clone(), cx).into_any();
    }
    let theme = cx.theme.clone();
    let thread = cx.data.active.get_untracked();
    let named = tools.clone();
    let name = Memo::new(move |_| {
        group_name(
            named
                .iter()
                .map(|tool| tool.call.with(|call| call.kind.clone())),
        )
    });
    let drawing = icon(|| icons::SEARCH, &theme, |theme| theme.dim_text);
    let text = Label::new(move || name.get()).style(|s| {
        s.flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .text_ellipsis()
    });
    let marks = tools.iter().map(|tool| tool_mark(tool, cx).into_any());
    let marks = Stack::horizontal()
        .children(marks.collect::<Vec<_>>())
        .style(|s| s.flex_row().flex_shrink(0.0).gap(4.0));
    let arrow = chevron(move || is_open, &theme);
    let header = Button::new()
        .children((drawing, text, marks, arrow))
        .semantics(move |node| {
            node.set_label(name.get());
            node.set_expanded(is_open);
        })
        .does(move || folds(is_open, "the list"), &theme)
        .on_click(move |_| thread.toggle_row(id))
        .style(move |s| {
            button_style(s, &theme(), ButtonKind::Ghost, false)
                .flex_row()
                .items_center()
                .width_full()
                .min_width(0.0)
                .gap(6.0)
                .padding_horiz(0.0)
                .padding_vert(1.0)
        });
    let mut views = vec![header.into_any()];
    if is_open {
        let list = tools
            .into_iter()
            .map(|tool| tool_call_view(tool, cx).into_any());
        let list = Stack::vertical()
            .children(list.collect::<Vec<_>>())
            .style(|s| {
                s.flex_col()
                    .width_full()
                    .min_width(0.0)
                    .gap(4.0)
                    .padding_left(20.0)
            });
        views.push(list.into_any());
    }
    Stack::vertical()
        .children(views)
        .semantics(move |node| {
            node.set_role(Role::Group);
            node.set_label(name.get());
        })
        .style(|s| s.flex_col().width_full().min_width(0.0).gap(4.0))
        .into_any()
}

#[cfg(test)]
mod tests {
    use acp::ToolKind;

    use super::group_name;

    #[test]
    fn a_group_is_named_by_what_is_in_it() {
        let name = |kinds: &[ToolKind]| group_name(kinds.iter().cloned());
        let (read, search) = (ToolKind::Read, ToolKind::Search);
        assert_eq!(name(&[read.clone(), read.clone()]), "2 files read");
        assert_eq!(
            name(&[search, read, ToolKind::Fetch, ToolKind::Fetch]),
            "1 file read, 1 search, 2 pages fetched"
        );
    }
}
