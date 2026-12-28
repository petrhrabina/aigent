//! What to do while the settings do not say how to start the bridge.

use floem::{
    IntoView, ParentView,
    accesskit::Role,
    views::{Decorators, Label, Stack},
};

use super::{
    context::{BridgeHelp, Cx},
    parts::{ButtonKind, code_block, dim_label, text_button},
};

pub(crate) fn no_bridge(cx: &Cx, help: Option<BridgeHelp>) -> impl IntoView + use<> {
    let theme = &cx.theme;
    let title =
        Label::new("The agent needs a bridge, which is not in the settings.")
            .style(|s| s.text_wrap().min_width(0.0).width_full());
    let mut views = vec![title.into_any()];
    if let Some(BridgeHelp {
        settings,
        open_settings,
    }) = help
    {
        let copied = settings.clone();
        let copy = cx.copy.clone();
        let buttons = Stack::horizontal()
            .children((
                text_button(
                    "Copy Bridge Settings",
                    theme,
                    ButtonKind::Plain,
                    || false,
                    move || copy(&copied),
                ),
                text_button(
                    "Open Settings File",
                    theme,
                    ButtonKind::Primary,
                    || false,
                    move || open_settings(),
                ),
            ))
            .style(|s| {
                s.flex_row()
                    .flex_wrap(floem::taffy::FlexWrap::Wrap)
                    .gap(8.0)
            });
        let advice = "It is a part of Builders. Add this to the settings file, with the path \
                      of Builders on this computer. The agent is ready once the file is saved.";
        views.push(
            dim_label(advice, theme)
                .style(|s| s.width_full())
                .into_any(),
        );
        views.push(code_block(settings, theme).into_any());
        views.push(buttons.into_any());
    }
    let data = cx.data.clone();
    let theme = theme.clone();
    Stack::vertical()
        .children(views)
        .accessible_role(Role::Group)
        .accessible_label("No Bridge")
        .style(move |s| {
            s.flex_col()
                .items_start()
                .width_full()
                .gap(8.0)
                .padding(10.0)
                .border_bottom(1.0)
                .border_color(theme().border)
                .apply_if(data.is_set_up(), |s| s.hide())
        })
}
