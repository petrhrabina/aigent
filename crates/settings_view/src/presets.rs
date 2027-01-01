//! What presets of Claude there are. They are written by hand, so a button opens their file.

use std::iter;

use gpui_kit::component::setting::{SettingField, SettingItem};
use gpui_kit::component::{
    ActiveTheme, Sizable, button::Button, h_flex, label::Label, v_flex,
};
use gpui_kit::{
    App, Axis, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    Styled, TestSupportExt, div,
};
use settings::{File, Preset, Setting};
use window::WindowState;

/// What a new thread can start with, each with its label, and which of them is the default. The user's own
/// presets need not have the default one, then it is none.
pub(crate) fn choices(
    state: &Entity<WindowState>,
    default: SharedString,
    cx: &App,
) -> (Vec<(SharedString, SharedString)>, SharedString) {
    let presets = state.read(cx).settings(cx).claude.presets.iter();
    let names = presets.map(|it| SharedString::from(it.name.clone()));
    let names: Vec<_> = names.collect();
    let is_there = names.contains(&default);
    let default = if is_there { default } else { "".into() };
    let none = ("".into(), "None".into());
    let names = names.into_iter().map(|name| (name.clone(), name));
    (iter::once(none).chain(names).collect(), default)
}

pub(crate) fn item(
    setting: &'static Setting,
    state: &Entity<WindowState>,
    cx: &App,
) -> SettingItem {
    let presets = state.read(cx).settings(cx).claude.presets.clone();
    let state = state.clone();
    let field = SettingField::<SharedString>::render(move |_, _, cx| {
        let state = state.clone();
        let rows = presets.iter().map(|it| row(it, cx)).collect::<Vec<_>>();
        v_flex()
            .id("presets")
            .test_support()
            .w_full()
            .gap_2()
            .children(
                presets.is_empty().then(|| {
                    Label::new("There are none, so the message has menus.")
                }),
            )
            .children(rows)
            .child(
                h_flex().child(
                    Button::new("open-presets")
                        .small()
                        .label("Write presets")
                        .tooltip("Open settings.toml, where the presets are written")
                        .on_click(move |_, _, cx| {
                            state.update(cx, |state, cx| {
                                state.open_file_of_settings(File::Settings, cx);
                            });
                        }),
                ),
            )
    });
    SettingItem::new(setting.title, field)
        .layout(Axis::Vertical)
        .description(setting.about)
}

fn row(preset: &Preset, cx: &App) -> impl IntoElement + use<> {
    let choices = [
        ("model", preset.model.as_deref()),
        ("effort", preset.effort.as_deref()),
        ("mode", preset.mode.as_deref()),
        (
            "with a text for",
            preset.system.as_ref().map(|_| "the system prompt"),
        ),
    ];
    let choices = choices.iter();
    let choices =
        choices.filter_map(|(what, it)| Some(format!("{what} {}", (*it)?)));
    let choices = choices.collect::<Vec<_>>().join(", ");
    h_flex()
        .w_full()
        .flex_wrap()
        .gap_x_3()
        .text_sm()
        .child(div().child(preset.name.clone()))
        .child(
            div()
                .min_w_0()
                .text_color(cx.theme().muted_foreground)
                .child(choices),
        )
}
