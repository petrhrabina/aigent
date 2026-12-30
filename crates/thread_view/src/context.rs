//! How full the context of Claude is: a thin bar, a number, and what takes the space when one points at
//! them.

use domain::ContextUse;
use gpui_kit::component::{
    ActiveTheme, Sizable, h_flex, progress::Progress, tooltip::Tooltip, v_flex,
};
use gpui_kit::{
    AnyElement, AnyView, App, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, TestSupportExt, Window, div,
};
use ui::{message, short_number};

/// Claude Code makes the conversation shorter by itself when it is nearly full.
const NEARLY_FULL: f32 = 80.;

#[expect(
    clippy::cast_precision_loss,
    reason = "a percent need not be exact to seven digits"
)]
fn percent(context: &ContextUse) -> Option<f32> {
    let max = context.max?;
    Some(context.used as f32 / max.max(1) as f32 * 100.)
}

/// `None` while the size of the whole is not known.
pub(crate) fn bar(context: &ContextUse, cx: &App) -> Option<AnyElement> {
    let percent = percent(context)?;
    let color = match percent {
        100.0.. => cx.theme().danger,
        NEARLY_FULL.. => cx.theme().warning,
        _ => cx.theme().info,
    };
    let bar = div()
        .id("context-bar")
        .test_support()
        .w_full()
        .px_3()
        .pt_2()
        .child(
            Progress::new("context-progress")
                .xsmall()
                .color(color)
                .value(percent),
        )
        .tooltip(detail(context));
    Some(bar.into_any_element())
}

/// The number next to the other choices.
pub(crate) fn number(context: &ContextUse, cx: &App) -> AnyElement {
    let text = match percent(context) {
        Some(percent) => format!("{percent:.0} %"),
        None => short_number(context.used),
    };
    div()
        .id("context")
        .test_support()
        .px_1()
        .child(message(text, cx))
        .tooltip(detail(context))
        .into_any_element()
}

fn detail(
    context: &ContextUse,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static + use<> {
    let used = short_number(context.used);
    let title = match (percent(context), context.max) {
        (Some(percent), Some(max)) => format!(
            "Context: {used} of {} tokens ({percent:.0} %)",
            short_number(max)
        ),
        _ => format!("Context: {used} tokens"),
    };
    let mut parts = context.parts.clone();
    parts.sort_by_key(|(_, tokens)| std::cmp::Reverse(*tokens));
    move |window, cx| {
        let (title, parts) = (title.clone(), parts.clone());
        Tooltip::element(move |_, _| {
            v_flex()
                .gap_1()
                .child(title.clone())
                .children(parts.iter().map(|(name, tokens)| {
                    h_flex()
                        .justify_between()
                        .gap_4()
                        .text_xs()
                        .child(name.clone())
                        .child(short_number(*tokens))
                }))
        })
        .build(window, cx)
    }
}
