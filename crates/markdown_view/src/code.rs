//! Blocks of code: with a header, and plain ones for what is shown as its source.

use std::{ops::RangeInclusive, rc::Rc};

use floem::{
    AnyView, IntoView, ParentView, accesskit,
    event::listener,
    reactive::{RwSignal, SignalGet, SignalUpdate},
    style::{CursorStyle, Style},
    taffy::Overflow,
    views::{Decorators, Empty, Label, Scroll, Stack},
};
use markdown::CodeBlock;
use tip::Tip;

use crate::{
    ctx::Ctx,
    inline::InlineText,
    layout::lines_of,
    styled::{TextKind, boxed, build_spec, plain_text_label, text_view},
    text::{MdText, TextRole},
    theme::MarkdownTheme,
};

/// Opacity of the background of a highlighted line, over the link colour.
const HIGHLIGHTED_LINE_ALPHA: f32 = 0.16;

/// A code block with its header and copy button.
pub(crate) fn code_view(ctx: &Ctx, block: &CodeBlock) -> AnyView {
    let code = without_last_line_end(&block.text);
    // A language that the file name shows needs no label of its own.
    let label = block.language.clone().filter(|language| {
        let extension = |name: &String| name.ends_with(&format!(".{language}"));
        !block.file_name.as_ref().is_some_and(extension)
    });
    let file_name = match &block.file_name {
        Some(name) => boxed(text_view(
            ctx,
            InlineText::plain(name.clone()),
            TextKind::FileName,
            None,
            false,
        ))
        .style(|s| s.min_width(0.0).overflow_x(Overflow::Clip))
        .debug_name("MarkdownCodeFile")
        .into_any(),
        None => plain_text_label(ctx, label.clone().unwrap_or_default()),
    };
    let language = match (&block.file_name, label) {
        (Some(_), Some(language)) => plain_text_label(ctx, language),
        _ => Empty::new().into_any(),
    };
    let theme = ctx.theme;
    let header = Stack::horizontal()
        .children((
            file_name,
            Empty::new().style(|s| s.flex_grow(1.0)),
            language,
            copy_button(ctx, code.clone()),
        ))
        .style(move |s| {
            s.flex_row()
                .items_center()
                .width_full()
                .min_width(0.0)
                .gap(6.0)
                .padding_horiz(theme.get().theme.box_padding)
        });
    let body = code_body(
        ctx,
        block.language.as_deref(),
        code,
        TextKind::Code,
        &block.highlighted,
    );
    Stack::vertical()
        .children((header, body))
        .style(move |s| code_box(s, &theme.get().theme))
        .debug_name("MarkdownCodeBlock")
        .into_any()
}

/// Something that is shown as its source: a box with nothing but the text.
pub(crate) fn source_view(ctx: &Ctx, source: &str, kind: TextKind) -> Stack {
    let theme = ctx.theme;
    let body = code_body(ctx, None, without_last_line_end(source), kind, &[]);
    Stack::vertical()
        .children((body,))
        .style(move |s| code_box(s, &theme.get().theme))
}

/// The final line ending of a block is not a line of its own.
fn without_last_line_end(text: &str) -> String {
    let code = text.strip_suffix('\n').unwrap_or(text);
    code.strip_suffix('\r').unwrap_or(code).to_string()
}

/// The box around code. Its content has the space on the sides, so that a
/// highlighted line reaches from edge to edge.
pub(crate) fn code_box(s: Style, theme: &MarkdownTheme) -> Style {
    s.flex_col()
        .width_full()
        .min_width(0.0)
        .padding_vert(theme.box_padding)
        .gap(4.0)
        .border_radius(6.0)
        .background(theme.code_block_background)
}

/// The text of a code block, which scrolls when it is wider than the box.
fn code_body(
    ctx: &Ctx,
    language: Option<&str>,
    code: String,
    kind: TextKind,
    highlighted: &[RangeInclusive<usize>],
) -> AnyView {
    let theme = ctx.theme;
    let highlighter = ctx
        .callbacks
        .highlight_code
        .clone()
        .zip(language.map(str::to_string));
    let lines = lines_of(&code, highlighted);
    let inline = InlineText::plain(code);
    let callbacks = ctx.callbacks.clone();
    let body = MdText::new(move || {
        let colors = highlighter
            .as_ref()
            .and_then(|(highlight, language)| highlight(language, &inline.text))
            .unwrap_or_default();
        let theme = theme.get();
        let mut spec = build_spec(&theme, &inline, kind, None, &colors);
        let color = theme.theme.link.multiply_alpha(HIGHLIGHTED_LINE_ALPHA);
        spec.lines = lines.iter().map(|line| (line.clone(), color)).collect();
        spec
    })
    .role(TextRole::Code)
    .on_copy(Rc::new(move |text| callbacks.copy(text)))
    .style(move |s| {
        // At least as wide as the box, and as the code when that is wider.
        s.min_width_full()
            .flex_shrink(0.0)
            .padding_horiz(theme.get().theme.box_padding)
    });
    Scroll::new(body)
        .scroll_style(|s| s.propagate_pointer_wheel(true))
        .style(|s| s.width_full().min_width(0.0))
        .debug_name("MarkdownCodeScroll")
        .into_any()
}

/// The look of the small buttons in the header of a block.
pub(crate) fn header_button_style(s: Style, theme: &MarkdownTheme) -> Style {
    let hover = theme.inline_code_background;
    s.font_size(theme.font_size * 0.8)
        .color(theme.dim_text)
        .padding_horiz(6.0)
        .padding_vert(1.0)
        .border_radius(4.0)
        .flex_shrink(0.0)
        .selectable(false)
        .cursor(CursorStyle::Pointer)
        .hover(move |s| s.background(hover))
}

/// What a button does, shown when the pointer rests on it.
pub(crate) trait Does: Decorators + Sized {
    fn does<S: Into<String>>(
        self,
        what: impl Fn() -> S + 'static,
        ctx: &Ctx,
    ) -> Self::Intermediate {
        let theme = ctx.theme;
        self.tip(move || {
            Label::new(what().into()).style(move |s| {
                let theme = theme.get();
                let theme = &theme.theme;
                s.padding_horiz(10.0)
                    .padding_vert(5.0)
                    .border(1.0)
                    .border_radius(6.0)
                    .border_color(theme.rule)
                    .background(theme.code_block_background)
                    .color(theme.text)
                    .font_size(theme.font_size * 0.9)
                    .selectable(false)
            })
        })
    }
}

impl<T: Decorators + Sized> Does for T {}

/// The button that copies a code block.
pub(crate) fn copy_button(ctx: &Ctx, code: String) -> AnyView {
    let theme = ctx.theme;
    let callbacks = ctx.callbacks.clone();
    let copied = RwSignal::new(false);
    Label::new(move || {
        if copied.get() {
            "Copied".to_string()
        } else {
            "Copy".to_string()
        }
    })
    .style(move |s| header_button_style(s, &theme.get().theme))
    .on_click(move |_| {
        callbacks.copy(code.clone());
        copied.set(true);
    })
    .on_event_cont(listener::PointerLeave, move |_, _| {
        if copied.get_untracked() {
            copied.set(false);
        }
    })
    .semantics(|node| {
        node.set_role(accesskit::Role::Button);
        node.set_label("Copy code");
    })
    .does(|| "Copy the code", ctx)
    .debug_name("MarkdownCopyButton")
    .into_any()
}
