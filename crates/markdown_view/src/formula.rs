//! Formulas on a line of their own.

use floem::{
    AnyView, IntoView, ParentView, accesskit,
    reactive::{Memo, SignalGet},
    views::{Decorators, Scroll, Stack, Svg},
};
use math::Setting;

use crate::{
    code::source_view,
    ctx::Ctx,
    drawing::{MATH_SCALE, rgba},
    styled::{TextKind, boxed},
};

/// A display formula in the middle of the view, or its source when it cannot
/// be typeset. One wider than the view scrolls.
pub(crate) fn formula_view(ctx: &Ctx, source: &str) -> AnyView {
    let theme = ctx.theme;
    let source = source.trim().to_string();
    let setting = Memo::new(move |_| {
        let theme = theme.get();
        Setting {
            display: true,
            font_size: theme.theme.font_size * MATH_SCALE,
            color: rgba(theme.theme.text),
        }
    });
    let ctx = ctx.clone();
    let name = source.clone();
    Stack::new()
        .children_from(
            move || setting.get(),
            move |setting| match math::render(&source, setting) {
                Ok(formula) => {
                    let (width, height) =
                        (formula.width, formula.height + formula.depth);
                    let picture = Svg::new(formula.svg)
                        .style(move |s| s.size(width, height).flex_shrink(0.0));
                    let content = boxed(picture).style(|s| {
                        s.min_width_full().flex_shrink(0.0).justify_center()
                    });
                    Scroll::new(content)
                        .scroll_style(|s| s.propagate_pointer_wheel(true))
                        .style(|s| s.width_full().min_width(0.0))
                        .debug_name("MarkdownFormula")
                        .into_any()
                }
                Err(error) => {
                    tracing::debug!(
                        source,
                        "formula is shown as its source: {error}"
                    );
                    source_view(&ctx, &source, TextKind::Code).into_any()
                }
            },
        )
        .style(|s| s.width_full().min_width(0.0))
        .semantics(move |node| {
            node.set_role(accesskit::Role::Math);
            node.set_label(name.as_str());
        })
        .debug_name("MarkdownMath")
        .into_any()
}
