//! The settings in the center of the window. `Settings` of the kit draws them from the table in the crate
//! `settings`, so a new setting needs nothing here. A change goes to `Preferences`, which writes the file.

mod fields;
mod plugins;
mod presets;

use std::rc::Rc;

use fields::{Fields, Set};
use gpui_kit::component::{
    ActiveTheme,
    alert::Alert,
    button::Button,
    h_flex,
    kbd::Kbd,
    setting::{SettingGroup, SettingItem, SettingPage, Settings, SettingsState},
    v_flex,
};
use gpui_kit::component::{Icon, Sizable};
use gpui_kit::{
    App, AppContext, Context, Entity, IntoElement, ParentElement, Render,
    SharedString, Styled, Task, Window, assets, div,
};
use plugin::Installed;
use serde_json::Value;
use settings::{File, SETTINGS};
use window::{View, WindowState};

/// A command with its key, for the list of them.
#[derive(Clone)]
pub struct CommandKey {
    pub label: SharedString,
    /// The name that a file of keys has for it.
    pub action: SharedString,
    /// The one that holds now.
    pub key: Option<Kbd>,
}

/// Who knows the commands.
pub type CommandKeys = fn(&Window, &App) -> Vec<CommandKey>;

pub struct SettingsView {
    state: Entity<WindowState>,
    /// Which page is shown and what is searched for.
    page: Entity<SettingsState>,
    fields: Fields,
    commands: CommandKeys,
    /// `None` when the window has none.
    plugins: Option<Entity<Installed>>,
    /// The folder of plugins that the shown ones were read for, `None` while the settings are not in sight.
    plugins_of: Option<String>,
    /// The names of the fonts are read when the settings are first shown.
    fonts: Option<Task<()>>,
}

impl SettingsView {
    pub fn new(
        state: Entity<WindowState>,
        plugins: Option<Entity<Installed>>,
        commands: CommandKeys,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&state, window, |this, _, window, cx| {
            if this.is_shown(cx) {
                this.read_fonts(window, cx);
                this.fields.follow(&this.state, window, cx);
                this.read_plugins(cx);
                cx.notify();
            } else {
                this.plugins_of = None;
            }
        })
        .detach();
        if let Some(plugins) = &plugins {
            cx.observe(plugins, |this, _, cx| {
                if this.is_shown(cx) {
                    cx.notify();
                }
            })
            .detach();
        }
        let this = cx.weak_entity();
        let set: Set = Rc::new(move |key, value, cx| {
            let set = this.update(cx, |this, cx| this.set(key, value, cx));
            if let Err(error) = set {
                tracing::debug!(%error, "a field has outlived the settings");
            }
        });
        Self {
            page: cx.new(|cx| SettingsState::new(window, cx)),
            fields: Fields::new(set, window, cx),
            state,
            plugins,
            plugins_of: None,
            commands,
            fonts: None,
        }
    }

    fn is_shown(&self, cx: &App) -> bool {
        self.state.read(cx).view == View::Settings
    }

    fn set(
        &mut self,
        key: &'static str,
        value: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let preferences = self.state.read(cx).preferences().clone();
        preferences.update(cx, |it, cx| it.set(key, value, cx));
    }

    /// Reads the plugins again when the settings come in sight, and when the file has another folder for them:
    /// the list there changes without a word.
    fn read_plugins(&mut self, cx: &mut Context<Self>) {
        let Some(plugins) = self.plugins.clone() else {
            return;
        };
        let preferences = self.state.read(cx).preferences().read(cx);
        let folder = &preferences.configuration().settings.plugins.folder;
        if self.plugins_of.as_ref() != Some(folder) {
            self.plugins_of = Some(folder.clone());
            plugins.update(cx, Installed::look_again);
        }
    }

    /// There are hundreds of them and the system takes its time.
    fn read_fonts(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.fonts.is_some() {
            return;
        }
        let system = cx.text_system().clone();
        let reading = cx.background_spawn(async move { system.all_font_names() });
        self.fonts = Some(cx.spawn_in(window, async move |this, cx| {
            let names = reading.await;
            let taken = this.update_in(cx, |this, window, cx| {
                this.fields.set_fonts(names, &this.state, window, cx);
                cx.notify();
            });
            if let Err(error) = taken {
                tracing::debug!(%error, "the fonts came after the window was closed");
            }
        }));
    }

    /// What is wrong in the files, above the settings: the values here are not those of a broken file.
    fn mistakes(&self, cx: &App) -> Vec<Alert> {
        let mistakes = self.state.read(cx).preferences().read(cx).mistakes().iter();
        let alerts = mistakes.map(|(of, mistakes)| {
            Alert::warning(
                SharedString::from(format!("mistakes-{of}")),
                mistakes.join("\n"),
            )
            .title(format!("There is a mistake in {of}"))
        });
        alerts.collect()
    }

    fn files(&self) -> impl IntoElement + use<> {
        let button = |id: &'static str, label: &'static str, does, file| {
            let state = self.state.clone();
            Button::new(id).small().label(label).tooltip(does).on_click(
                move |_, _, cx| {
                    state.update(cx, |state, cx| {
                        state.open_file_of_settings(file, cx);
                    });
                },
            )
        };
        h_flex()
            .flex_shrink_0()
            .justify_end()
            .gap_2()
            .child(button(
                "open-settings-file",
                "Open settings.toml",
                "Write the settings by hand, a change is seen at once",
                File::Settings,
            ))
            .child(button(
                "open-keymap-file",
                "Open keymap.toml",
                "Change the keys by hand, a change holds at once",
                File::Keys,
            ))
    }

    fn pages(&self, window: &Window, cx: &Context<Self>) -> Vec<SettingPage> {
        let settings = self.state.read(cx).settings(cx).clone();
        let values = settings.values();
        let page = |title: &'static str, section: &str, icon: assets::IconName| {
            let of_section = SETTINGS.iter().filter(|it| {
                it.key.split_once('.').is_some_and(|(of, _)| of == section)
            });
            let items = of_section.map(|setting| {
                let value = setting.value(&values).cloned().unwrap_or_default();
                let field = self.fields.item(setting, &value, &self.state, cx);
                field.id(setting.key).keywords([setting.key])
            });
            SettingPage::new(title)
                .icon(Icon::new(icon))
                .group(SettingGroup::new().items(items))
        };
        let plugins = self.plugins.as_ref();
        let plugins = plugins.map(|it| plugins::groups(it, cx));
        let keys = (self.commands)(window, cx).into_iter().map(key_item);
        let keys = SettingPage::new("Keys")
            .icon(Icon::new(assets::IconName::Keyboard))
            .description(
                "The commands with their names for keymap.toml, where a key can be changed.",
            )
            .group(SettingGroup::new().items(keys));
        vec![
            page("Window", "window", assets::IconName::AppWindow),
            page("Editor", "editor", assets::IconName::FilePen),
            page("Terminal", "terminal", assets::IconName::SquareTerminal),
            page("Files", "files", assets::IconName::Folder),
            page("Claude Code", "claude", assets::IconName::MessagesSquare),
            page("Plugins", "plugins", assets::IconName::Puzzle)
                .groups(plugins.unwrap_or_default()),
            keys,
        ]
    }
}

fn key_item(command: CommandKey) -> SettingItem {
    let words = [command.label.clone(), command.action.clone()];
    SettingItem::render(move |_, _, cx| {
        let theme = cx.theme();
        h_flex()
            .w_full()
            .gap_3()
            .text_sm()
            .child(div().flex_1().min_w_0().child(command.label.clone()))
            .child(
                div()
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(command.action.clone()),
            )
            .child(
                h_flex()
                    .w_32()
                    .flex_shrink_0()
                    .justify_end()
                    .children(command.key.clone()),
            )
    })
    .keywords(words)
}

impl Render for SettingsView {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .size_full()
            .gap_2()
            .child(self.files())
            .children(self.mistakes(cx))
            .child(
                div().w_full().flex_1().min_h_0().child(
                    Settings::new("settings")
                        .state(&self.page)
                        .pages(self.pages(window, cx)),
                ),
            )
    }
}
