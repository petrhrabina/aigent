//! The editor of the text of a draft, in a box of a fixed height that scrolls.

use editor::{EditorData, first_line::keep_first_line, view::editor_view};
use floem::{
    ParentView, View,
    event::listener,
    kurbo::{Rect, Vec2},
    prelude::SignalTrack,
    reactive::{Memo, RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::CursorStyle,
    views::{
        Decorators, Scroll, Stack,
        editor::view::{LineRegion, cursor_caret},
    },
};
use settings::color::LapceColor;
use ui::{
    pointer::{capture_pointer, offset_state},
    viewport::OnViewport,
};

use crate::panel::WorkflowsPanel;

/// The space between the text and the edge of the box.
const PADDING: (f64, f64) = (8.0, 6.0);
const HEIGHT: f32 = 140.0;

pub(super) fn editor_box(panel: &WorkflowsPanel) -> impl View + use<> {
    let config = panel.common.config;
    let editor = panel.draft.clone();
    let cursor = editor.cursor();
    let viewport = editor.viewport();
    let window_origin = editor.window_origin();
    let scroll_to = editor.scroll_to();
    let editor = RwSignal::new(editor);
    let is_active = panel.has_focus(true);
    let debug_breakline = Memo::new(move |_| None);
    let padding = Vec2::new(PADDING.0, PADDING.1);

    let text = editor_view(editor.get_untracked(), debug_breakline, is_active)
        .style(|s| s.flex_grow(1.0))
        .semantics(|node| node.set_label("Text of the draft"));
    editor
        .get_untracked()
        .editor
        .editor_view_id
        .set(Some(text.id()));
    keep_first_line(editor);
    let content = Stack::new()
        .children(text)
        .style(move |s| {
            s.absolute()
                .min_size_full()
                .padding_horiz(PADDING.0)
                .padding_vert(PADDING.1)
                .hover(|s| s.cursor(CursorStyle::Text))
        })
        .on_event_cont(listener::PointerDown, {
            let panel = panel.clone();
            move |cx, event| {
                panel.focus(true);
                let mut event_in_text = event.clone();
                offset_state(&mut event_in_text.state, padding);
                capture_pointer(cx, event);
                editor.get_untracked().pointer_down(&event_in_text);
            }
        })
        .on_event_stop(listener::PointerMove, move |_, event| {
            let mut event = event.clone();
            offset_state(&mut event.current, padding);
            editor.get_untracked().pointer_move(&event);
        })
        .on_event_stop(listener::PointerUp, move |_, event| {
            let mut event = event.clone();
            offset_state(&mut event.state, padding);
            editor.get_untracked().pointer_up(&event);
        });
    let scroll = Scroll::new(content)
        .on_event_stop(listener::VisualChanged, move |_, e| {
            window_origin.set(e.visual_window_origin() + PADDING);
        })
        .on_viewport(move |rect| {
            // Text is wrapped at its width, and has room on both sides.
            let x1 = rect.x1 - 2.0 * PADDING.0;
            viewport.set(Rect { x1, ..rect });
            editor.with_untracked(EditorData::note_first_line);
        })
        .scroll_to(move || scroll_to.get().map(|to| to.to_point()))
        .ensure_visible(move || {
            let cursor = cursor.get();
            let offset = cursor.offset();
            let e_data = editor.get_untracked();
            e_data.doc_signal().track();
            e_data.kind.track();
            e_data.show_caret.track();
            let height = viewport.with_untracked(|viewport| viewport.height());
            e_data.lay_out_from_first_line(height);
            let LineRegion { x, width, rvline } = cursor_caret(
                &e_data.editor,
                offset,
                !cursor.is_insert(),
                cursor.affinity(),
            );
            let line_height = config.get_untracked().editor.line_height();
            let vline = e_data.editor.vline_of_rvline(rvline);
            Rect::from_origin_size(
                (x, (vline.get() * line_height) as f64),
                (width, line_height as f64),
            )
            .inflate(30.0, 10.0)
        })
        .style(|s| s.absolute().size_full());

    Stack::new()
        .children(scroll)
        .style(move |s| {
            let config = config.get();
            s.width_full()
                .height(HEIGHT)
                .border(1.0)
                .border_radius(6.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .background(config.color(LapceColor::EDITOR_BACKGROUND))
        })
        .debug_name("Draft Text")
}
