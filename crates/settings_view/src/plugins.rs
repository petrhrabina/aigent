//! The page of the plugins: what is installed and what can be, how each one is and what can be done with it.

use gpui_kit::component::{
    ActiveTheme, Sizable,
    alert::Alert,
    button::Button,
    h_flex,
    setting::{SettingGroup, SettingItem},
    tag::Tag,
    v_flex,
};
use gpui_kit::{
    App, Context, Entity, InteractiveElement, ParentElement, SharedString, Styled,
    TestSupportExt, Window, div, prelude::FluentBuilder,
};
use language::{LANGUAGES, Language};
use plugin::{Installed, List, ListSource, Plugin, PluginState};
use ui::confirm;

/// What a button does with the plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Install,
    Update,
    Restart,
    TurnOff,
    TurnOn,
    Remove,
}

impl Action {
    /// Those that make sense now, in the order of the buttons.
    fn of(plugin: &Plugin) -> Vec<Self> {
        let mut actions = match plugin.state {
            PluginState::NotInstalled => return vec![Self::Install],
            PluginState::Installing => return Vec::new(),
            PluginState::Running | PluginState::Failed(_) => {
                vec![Self::Restart, Self::TurnOff, Self::Remove]
            }
            PluginState::Sleeping => vec![Self::TurnOff, Self::Remove],
            PluginState::Off => vec![Self::TurnOn, Self::Remove],
        };
        if plugin.update.is_some() {
            actions.insert(0, Self::Update);
        }
        actions
    }

    /// The start of the id of the button, its label and its tooltip.
    fn words(self, plugin: &Plugin) -> (&'static str, &'static str, String) {
        match self {
            Self::Install => (
                "install",
                "Install",
                "Install it from the folder of plugins. It starts with the first file that it is for"
                    .to_string(),
            ),
            Self::Update => {
                let version = plugin.update.as_deref().unwrap_or_default();
                let does = if version == plugin.version {
                    format!(
                        "Install version {version} again, the folder of plugins has another build of it"
                    )
                } else {
                    format!("Install version {version} in place of {}", plugin.version)
                };
                ("update", "Update", does)
            }
            Self::Restart => (
                "restart",
                "Restart",
                "End it with its language servers and start it again".to_string(),
            ),
            Self::TurnOff => (
                "turn-off",
                "Turn Off",
                "End it with its language servers. It does not start until it is turned on"
                    .to_string(),
            ),
            Self::TurnOn => (
                "turn-on",
                "Turn On",
                "Let it start with the files that it is for".to_string(),
            ),
            Self::Remove => (
                "remove",
                "Remove",
                "Delete it from this computer, after a question".to_string(),
            ),
        }
    }

    fn start(
        self,
        plugin: &Plugin,
        plugins: &Entity<Installed>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let id = &plugin.id;
        if self == Self::Remove {
            let (plugins, id) = (plugins.clone(), id.clone());
            let text = format!(
                "{} ends with its language servers and its folder is deleted. It does not come back by itself, but it can be installed again from the folder of plugins.",
                plugin.name
            );
            let remove = move |cx: &mut App| {
                plugins.update(cx, |it, cx| it.remove(&id, cx));
            };
            confirm("Remove the plugin?", text, "Remove", remove, window, cx);
            return;
        }
        plugins.update(cx, |it, cx| match self {
            Self::Install | Self::Update => it.install(id, cx),
            Self::Restart => it.restart(id, cx),
            Self::TurnOff => it.turn_off(id, cx),
            Self::TurnOn => it.turn_on(id, cx),
            Self::Remove => {}
        });
    }
}

/// What is shown under the setting with the folder of plugins.
pub(crate) fn groups<V>(
    plugins: &Entity<Installed>,
    cx: &Context<V>,
) -> Vec<SettingGroup> {
    let Some(list) = plugins.read(cx).list() else {
        let reading = SettingItem::render(|_, _, cx| {
            ui::message("The plugins are being read…", cx)
        });
        return vec![SettingGroup::new().item(reading)];
    };
    let is_here = |it: &&Plugin| it.state != PluginState::NotInstalled;
    let rows = |title: &'static str, of: Vec<&Plugin>| {
        let rows = of.into_iter().map(|it| row(it.clone(), plugins.clone()));
        SettingGroup::new().title(title).items(rows)
    };
    let (installed, others) = list.plugins.iter().partition(is_here);
    let mut groups: Vec<_> = notice(list).into_iter().collect();
    groups.push(rows("Installed", installed));
    groups.push(rows("Not Installed", others));
    groups
}

/// Why there is nothing to install.
fn notice(list: &List) -> Option<SettingGroup> {
    let (title, text) = match &list.source {
        ListSource::NoFolder => (
            "There is no folder to install plugins from",
            "Write the folder of a repository with plugins above. It is the one that has index.toml."
                .to_string(),
        ),
        ListSource::Unreadable(why) => {
            ("No plugin can be installed or updated", format!("{why}."))
        }
        ListSource::Read if list.plugins.is_empty() => (
            "There is no plugin",
            "None is installed and the list in the folder of plugins is empty."
                .to_string(),
        ),
        ListSource::Read => return None,
    };
    let is_fault = matches!(list.source, ListSource::Unreadable(_));
    let item = SettingItem::render(move |_, _, _| {
        let alert = if is_fault {
            Alert::warning
        } else {
            Alert::info
        };
        div()
            .id("plugins-notice")
            .w_full()
            .test_support()
            .child(alert("alert", text.clone()).title(title))
    });
    Some(SettingGroup::new().item(item))
}

fn row(plugin: Plugin, plugins: Entity<Installed>) -> SettingItem {
    let id = plugin.id.to_string();
    let languages: Vec<_> = plugin.languages.iter().map(|it| name_of(it)).collect();
    let languages = SharedString::from(languages.join(", "));
    let words = [
        plugin.name.clone().into(),
        id.clone().into(),
        languages.clone(),
    ];
    SettingItem::render(move |_, _, cx| {
        let theme = cx.theme();
        let fault = match &plugin.state {
            PluginState::Failed(why) => Some(format!("{why}.")),
            _ => None,
        };
        let about = v_flex()
            .flex_1()
            .min_w_48()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .child(div().text_sm().child(plugin.name.clone()))
                    .child(ui::message(plugin.version.clone(), cx))
                    .child(tag(&plugin.state)),
            )
            .child(ui::message(languages.clone(), cx))
            .when_some(fault, |this, fault| {
                this.child(div().text_xs().text_color(theme.danger).child(fault))
            });
        let actions = Action::of(&plugin).into_iter().map(|action| {
            let (start, label, does) = action.words(&plugin);
            let (plugin, plugins) = (plugin.clone(), plugins.clone());
            Button::new(SharedString::from(format!("{start}-{}", plugin.id)))
                .small()
                .outline()
                .label(label)
                .tooltip(does)
                .on_click(move |_, window, cx| {
                    action.start(&plugin, &plugins, window, cx);
                })
        });
        h_flex()
            .w_full()
            .flex_wrap()
            .gap_3()
            .child(about)
            .child(h_flex().flex_shrink_0().gap_2().children(actions))
    })
    .id(SharedString::from(format!("plugin-{id}")))
    .keywords(words)
}

/// The language as the user knows it, `TypeScript React` for `typescriptreact`. A plugin can be for one that
/// has no name here.
fn name_of(language: &str) -> &str {
    let is_named =
        |it: &&Language| it.name.replace(' ', "").eq_ignore_ascii_case(language);
    Language::called(language)
        .or_else(|| LANGUAGES.iter().find(is_named))
        .map_or(language, |it| it.name)
}

fn tag(state: &PluginState) -> Tag {
    let (tag, text) = match state {
        PluginState::NotInstalled => (Tag::secondary(), "Not installed"),
        PluginState::Installing => (Tag::info(), "Installing"),
        PluginState::Running => (Tag::success(), "Running"),
        PluginState::Sleeping => (Tag::secondary(), "Sleeping"),
        PluginState::Off => (Tag::secondary(), "Off"),
        PluginState::Failed(_) => (Tag::danger(), "Failed"),
    };
    tag.outline().small().child(text)
}
