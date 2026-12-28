//! What a finished turn has changed: its files with the counts of their lines.

use floem::{
    AnyView, IntoView, ParentView,
    accesskit::Role,
    reactive::{RwSignal, SignalGet, SignalUpdate},
    views::{Button, Decorators, Label, Stack},
};

use super::{
    context::Cx,
    diff::counts_view,
    icons,
    parts::{
        ButtonKind, Does, button_style, card_style, icon, icon_button, text_button,
    },
};
use crate::{
    changes::{Counts, FileEdit, counts},
    transcript::EntryId,
};

/// How many files are named before the rest is asked for.
const FILES: usize = 8;

pub(crate) fn changes_view(turn: EntryId, cx: &Cx) -> impl IntoView + use<> {
    let theme = cx.theme.clone();
    let thread = cx.data.active.get_untracked();
    let files = thread.changes_of(turn);
    let each: Vec<Counts> = files.iter().map(|file| counts(&file.hunks)).collect();
    let all = each.iter().fold(Counts::default(), |all, one| Counts {
        added: all.added + one.added,
        removed: all.removed + one.removed,
    });
    let title = match files.len() {
        1 => "1 file changed".to_string(),
        many => format!("{many} files changed"),
    };
    let header = Stack::horizontal()
        .children((Label::new(title.clone()), counts_view(all, &theme)))
        .style(|s| s.flex_row().items_center().gap(8.0));

    let more = files.len().saturating_sub(FILES);
    let shows_all = RwSignal::new(more == 0);
    let row_cx = cx.clone();
    let cwd = thread.cwd.clone();
    let rows: Vec<_> = files.into_iter().zip(each).collect();
    let list = Stack::vertical()
        .children_from(
            move || shows_all.get(),
            move |shows_all| {
                let shown = if shows_all { rows.len() } else { FILES };
                let rows = rows.iter().take(shown);
                rows.map(|(file, counts)| {
                    file_row(turn, file, *counts, &cwd, &row_cx)
                })
                .collect::<Vec<_>>()
            },
        )
        .style(|s| s.flex_col().width_full().min_width(0.0));
    let rest = text_button(
        &format!("Show {more} More"),
        "Show all changed files",
        &theme,
        ButtonKind::Ghost,
        || false,
        move || {
            thread.resizes(true);
            shows_all.set(true);
        },
    )
    .style(move |s| s.apply_if(shows_all.get(), |s| s.hide()));
    Stack::vertical()
        .children((header, list, rest))
        .accessible_role(Role::Group)
        .accessible_label(title)
        .style(move |s| card_style(s, &theme()))
}

/// A file: a click shows what has changed in it, the button beside opens it.
fn file_row(
    turn: EntryId,
    file: &FileEdit,
    counts: Counts,
    cwd: &std::path::Path,
    cx: &Cx,
) -> AnyView {
    let theme = cx.theme.clone();
    let path = file.path.strip_prefix(cwd).unwrap_or(&file.path);
    let name = path.display().to_string();
    let drawing = icon(|| icons::DIFF, &theme, |theme| theme.dim_text);
    let text = Label::new(name.clone()).style(|s| {
        s.flex_grow(1.0)
            .flex_basis(0.0)
            .min_width(0.0)
            .text_ellipsis()
    });
    let open_diff = cx.open_diff.clone();
    let named = name.clone();
    let thread = cx.data.active.get_untracked();
    let changed = file.path.clone();
    let style_theme = theme.clone();
    let line = Button::new()
        .children((drawing, text, counts_view(counts, &theme)))
        .accessible_label(format!("Changes of {name}"))
        .does(move || format!("Show what has changed in {named}"), &theme)
        .on_click(move |_| {
            // The agent may have changed the file again since the row was made.
            let files = thread.changes_of(turn);
            if let Some(edit) = files.iter().find(|file| file.path == changed) {
                open_diff(edit);
            }
        })
        .style(move |s| {
            button_style(s, &style_theme(), ButtonKind::Ghost, false)
                .flex_row()
                .items_center()
                .flex_grow(1.0)
                .flex_basis(0.0)
                .min_width(0.0)
                .gap(6.0)
                .padding_horiz(0.0)
                .padding_vert(2.0)
        });
    let open_path = cx.open_path.clone();
    let path = file.path.clone();
    let line_at = file.hunks.first().and_then(|hunk| hunk.line);
    let open = icon_button(
        icons::OPEN_FILE,
        format!("Open {name}"),
        &theme,
        move || open_path(&path, line_at),
    );
    Stack::horizontal()
        .children((line, open))
        .style(|s| s.flex_row().items_center().width_full().gap(6.0))
        .into_any()
}
