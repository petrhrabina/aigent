//! The buttons by which the user decides about a permission request.

use acp::{PermissionOption, PermissionOptionKind};
use floem::{
    AnyView, IntoView, ParentView,
    reactive::{SignalGet, SignalWith},
    views::{Decorators, Empty, Label, Stack},
};

use super::{
    context::Cx,
    parts::{ButtonKind, asked_button, dim_label, text_button},
};
use crate::transcript::{PermissionRequest, PermissionState, ToolCallEntry};

pub(crate) fn permission_view(
    tool: &ToolCallEntry,
    cx: &Cx,
) -> impl IntoView + use<> {
    let permission = tool.permission;
    let is_nested = cx.is_nested;
    // What a subagent asks has buttons outside of its card.
    let is_shown = move || {
        permission.with(|permission| {
            let mut permission = permission.iter();
            permission.any(|permission| !(is_nested && permission.is_pending()))
        })
    };
    let cx = cx.clone();
    Stack::horizontal()
        .children_from(
            move || permission.get().filter(|_| is_shown()),
            move |request| match request {
                Some(request) => permission_parts(&request, &cx),
                None => Vec::new(),
            },
        )
        .style(move |s| {
            s.flex_row()
                .flex_wrap(floem::taffy::FlexWrap::Wrap)
                .items_center()
                .width_full()
                .min_width(0.0)
                .gap(6.0)
                .apply_if(!is_shown(), |s| s.hide())
        })
}

fn permission_parts(request: &PermissionRequest, cx: &Cx) -> Vec<AnyView> {
    let theme = cx.theme.clone();
    match &request.state {
        PermissionState::Pending => {
            let warning = theme.clone();
            let mut views = vec![
                Label::new("Permission required")
                    .style(move |s| {
                        let theme = warning();
                        s.color(theme.warning)
                            .font_size(theme.small_font_size)
                            .selectable(false)
                    })
                    .into_any(),
                Empty::new().style(|s| s.flex_grow(1.0)).into_any(),
            ];
            let yes = request
                .options
                .iter()
                .position(|option| option.kind == PermissionOptionKind::AllowOnce);
            for (at, option) in request.options.iter().enumerate() {
                let is_yes = yes == Some(at);
                views.push(permission_button(request, at + 1, option, is_yes, cx));
            }
            let data = cx.data.clone();
            let id = request.id;
            let cancel = text_button(
                "Cancel",
                "Close the question without allowing it",
                &theme,
                ButtonKind::Plain,
                || false,
                move || data.dismiss_permission(id),
            );
            views.push(cancel.into_any());
            views
        }
        PermissionState::Selected(_) => {
            let (text, allowed) = match request.selected_option() {
                Some(option) if option.kind.is_allow() => {
                    (format!("Allowed: {}", option.name), true)
                }
                Some(option) => (format!("Rejected: {}", option.name), false),
                None => ("Answered".to_string(), true),
            };
            vec![
                Label::new(text)
                    .style(move |s| {
                        let theme = theme();
                        s.color(if allowed { theme.success } else { theme.error })
                            .font_size(theme.small_font_size)
                    })
                    .into_any(),
            ]
        }
        PermissionState::Cancelled => {
            vec![dim_label("Permission request cancelled", &theme).into_any()]
        }
    }
}

/// `is_yes` marks the option most would pick.
fn permission_button(
    request: &PermissionRequest,
    number: usize,
    option: &PermissionOption,
    is_yes: bool,
    cx: &Cx,
) -> AnyView {
    let data = cx.data.clone();
    let id = request.id;
    let option_id = option.option_id.clone();
    let kind = if is_yes {
        ButtonKind::Primary
    } else {
        ButtonKind::Plain
    };
    let name = if option.name.is_empty() {
        option.option_id.to_string()
    } else {
        option.name.clone()
    };
    let does = match option.kind {
        PermissionOptionKind::AllowOnce => "Allow this once",
        PermissionOptionKind::AllowAlways => "Allow this and do not ask again",
        PermissionOptionKind::RejectOnce => "Do not allow this",
        PermissionOptionKind::RejectAlways => "Never allow this",
        _ => "Give this answer",
    };
    let does = format!("{does} (key {number})");
    asked_button(number, &name, does, &cx.theme, kind, move || {
        data.decide(id, option_id.clone());
    })
    .into_any()
}
