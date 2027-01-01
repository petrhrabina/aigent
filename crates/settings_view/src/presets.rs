//! What presets and profiles of Claude there are. They are written by hand, so a button opens their file.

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
    let presets = &state.read(cx).settings(cx).claude.presets;
    let list = List {
        id: "presets",
        rows: presets.iter().map(preset).collect(),
        none: "There are none, so the message has menus.",
        open: ("open-presets", "Write presets"),
        tip: "Open settings.toml, where the presets are written",
    };
    list.item(setting, state)
}

/// The same for the profiles.
pub(crate) fn profiles(
    setting: &'static Setting,
    state: &Entity<WindowState>,
    cx: &App,
) -> SettingItem {
    let claude = &state.read(cx).settings(cx).claude;
    let profiles = claude.profiles.iter().map(|it| {
        let offered = claude.presets_of(&it.name).into_iter();
        let offered = offered.map(|it| it.name).collect::<Vec<_>>();
        let folder = it.written_folder().to_string();
        let about = match &offered[..] {
            [] => format!("{folder}, without presets"),
            offered => format!("{folder}, presets {}", offered.join(", ")),
        };
        (it.name.clone(), about)
    });
    let list = List {
        id: "profiles",
        rows: profiles.collect(),
        none: "There are none, so all threads are of the usual folder.",
        open: ("open-profiles", "Write profiles"),
        tip: "Open settings.toml, where the profiles are written",
    };
    list.item(setting, state)
}

/// What is written by hand and here only to look at.
struct List {
    id: &'static str,
    /// The name of each and what is known of it.
    rows: Vec<(String, String)>,
    /// What is said when there is nothing.
    none: &'static str,
    /// The id and the label of the button that opens the file.
    open: (&'static str, &'static str),
    tip: &'static str,
}

impl List {
    fn item(
        self,
        setting: &'static Setting,
        state: &Entity<WindowState>,
    ) -> SettingItem {
        let Self {
            id,
            rows,
            none,
            open: (button, label),
            tip,
        } = self;
        let state = state.clone();
        let field = SettingField::<SharedString>::render(move |_, _, cx| {
            let state = state.clone();
            let button = Button::new(button)
                .small()
                .label(label)
                .tooltip(tip)
                .on_click(move |_, _, cx| {
                    state.update(cx, |state, cx| {
                        state.open_file_of_settings(File::Settings, cx);
                    });
                });
            v_flex()
                .id(id)
                .test_support()
                .w_full()
                .gap_2()
                .children(rows.is_empty().then(|| Label::new(none)))
                .children(rows.iter().map(|(name, about)| row(name, about, cx)))
                .child(h_flex().child(button))
        });
        SettingItem::new(setting.title, field)
            .layout(Axis::Vertical)
            .description(setting.about)
    }
}

fn preset(preset: &Preset) -> (String, String) {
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
    (preset.name.clone(), choices.collect::<Vec<_>>().join(", "))
}

fn row(name: &str, about: &str, cx: &App) -> impl IntoElement + use<> {
    h_flex()
        .w_full()
        .flex_wrap()
        .gap_x_3()
        .text_sm()
        .child(div().child(name.to_string()))
        .child(
            div()
                .min_w_0()
                .text_color(cx.theme().muted_foreground)
                .child(about.to_string()),
        )
}
