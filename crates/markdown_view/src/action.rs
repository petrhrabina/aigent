//! Buttons that ask the host to do something.

use floem::{
    AnyView, IntoView, ParentView, accesskit,
    reactive::SignalGet,
    style::CursorStyle,
    views::{Decorators, Label, Stack},
};
use markdown::Action;

use crate::{
    action_state::{ActionReply, ActionState},
    code::Does,
    ctx::Ctx,
};

/// An action as a button. While the host works on it, it cannot be clicked,
/// and what went wrong is under it.
pub(crate) fn action_view(ctx: &Ctx, action: &Action) -> AnyView {
    let theme = ctx.theme;
    let state = ctx.action_state(action);
    let handler = ctx.callbacks.on_action.clone();
    let has_handler = handler.is_some();
    let is_ready = move || has_handler && state.get() != ActionState::Busy;
    let button = {
        let label = action.label.clone();
        let name = label.clone();
        let told = action.confirm.clone().unwrap_or_else(|| label.clone());
        let action = action.clone();
        Label::new(move || match state.get() {
            ActionState::Busy => format!("{label}\u{2026}"),
            ActionState::Idle | ActionState::Failed(_) => label.clone(),
        })
        .style(move |s| {
            let theme = theme.get();
            let theme = &theme.theme;
            let s = s
                .font_size(theme.font_size)
                .padding_horiz(theme.box_padding)
                .padding_vert((theme.box_padding * 0.35).round())
                .border(1.0)
                .border_radius(6.0)
                .selectable(false);
            if is_ready() {
                let hover = theme.link.multiply_alpha(0.25);
                s.color(theme.text)
                    .border_color(theme.link)
                    .background(theme.link.multiply_alpha(0.12))
                    .cursor(CursorStyle::Pointer)
                    .hover(move |s| s.background(hover))
            } else {
                s.color(theme.dim_text).border_color(theme.rule)
            }
        })
        .on_click(move |_| {
            let Some(handler) = &handler else {
                tracing::debug!(
                    method = action.method,
                    "action clicked but no handler is set"
                );
                return;
            };
            if state.get_untracked() != ActionState::Busy {
                handler(&action, ActionReply::new(state));
            }
        })
        .semantics(move |node| {
            node.set_role(accesskit::Role::Button);
            node.set_label(name.as_str());
            if is_ready() {
                node.add_action(accesskit::Action::Click);
            } else {
                node.set_disabled();
            }
            if state.get() == ActionState::Busy {
                node.set_busy();
            }
        })
        .does(move || told.clone(), ctx)
        .debug_name("MarkdownActionButton")
    };
    let error = Label::new(move || match state.get() {
        ActionState::Failed(message) => message,
        ActionState::Idle | ActionState::Busy => String::new(),
    })
    .style(move |s| {
        let theme = theme.get();
        let is_failed = matches!(state.get(), ActionState::Failed(_));
        s.color(theme.theme.error)
            .font_size(theme.theme.font_size)
            .max_width_full()
            .apply_if(!is_failed, |s| s.hide())
    })
    .accessible_role(accesskit::Role::Alert)
    .debug_name("MarkdownActionError");
    Stack::vertical()
        .children((button, error))
        .style(|s| {
            s.flex_col()
                .items_start()
                .width_full()
                .min_width(0.0)
                .gap(4.0)
        })
        .debug_name("MarkdownAction")
        .into_any()
}
