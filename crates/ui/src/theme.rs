//! The look of the window by the settings: the theme with its colours, the fonts and their sizes. The
//! themes are those of the kit, One Dark, and the files of the user in the format of the kit.

use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::{Theme, ThemeConfig, ThemeMode, ThemeRegistry};
use gpui_kit::{App, Global, SharedString, px};
use settings::{Settings, ThemeChoice};

const ONE_DARK: &str = include_str!("../themes/one-dark.json");

/// The settings that the window has on now.
struct Worn(Arc<Settings>);

impl Global for Worn {}

/// The folder with the themes of the user.
struct Folder {
    path: PathBuf,
    /// The first read has not ended, so a theme can be missing only for now.
    is_read: bool,
}

impl Global for Folder {}

/// Puts the default look on. Is called once at the start, after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    let loaded = ThemeRegistry::global_mut(cx)
        .load_themes_from_str(ONE_DARK)
        .map_err(io::Error::other);
    if let Err(error) = &loaded {
        tracing::error!(
            error = error as &dyn std::error::Error,
            "the theme cannot be loaded"
        );
    }
    cx.set_global(Worn(Arc::default()));
    dress(cx);
    // A file with a theme has changed. The kit has its own theme on then, without the settings.
    cx.observe_global::<ThemeRegistry>(dress).detach();
}

/// Reads the themes of the user from the folder, now and after each change of it.
pub fn watch_themes(folder: PathBuf, cx: &mut App) {
    cx.set_global(Folder {
        path: folder.clone(),
        is_read: false,
    });
    let watched = ThemeRegistry::watch_dir(folder, cx, |cx| {
        cx.global_mut::<Folder>().is_read = true;
    });
    if let Err(error) = watched {
        tracing::error!("the themes of the user are not read: {error:#}");
    }
}

/// The folder with the themes of the user, `None` in a window that has none.
pub fn themes_folder(cx: &App) -> Option<PathBuf> {
    cx.try_global::<Folder>().map(|it| it.path.clone())
}

/// Whether these settings want a dark theme now.
pub fn is_dark(settings: &Settings, cx: &App) -> bool {
    mode(settings, cx).is_dark()
}

fn mode(settings: &Settings, cx: &App) -> ThemeMode {
    match settings.window.theme {
        ThemeChoice::Dark => ThemeMode::Dark,
        ThemeChoice::Light => ThemeMode::Light,
        ThemeChoice::System => cx.window_appearance().into(),
    }
}

/// Puts the look of these settings on, when it is another one.
pub fn wear(settings: &Arc<Settings>, cx: &mut App) {
    if cx.global::<Worn>().0 != *settings {
        cx.set_global(Worn(settings.clone()));
        dress(cx);
    }
}

/// The same after something else has changed: the themes, or the system is light now.
fn dress(cx: &mut App) {
    let settings = cx.global::<Worn>().0.clone();
    let mode = mode(&settings, cx);
    let [dark, light] = [ThemeMode::Dark, ThemeMode::Light].map(|mode| {
        let theme = chosen(&settings, mode, cx).or_else(|| {
            // One that is gone, or is not read yet.
            chosen(&Settings::default(), mode, cx)
        });
        theme.unwrap_or_else(|| {
            let registry = ThemeRegistry::global(cx);
            registry.default_themes()[&mode].clone()
        })
    });
    let (family, size) = settings.window_font();
    let (code_family, code_size) = settings.editor_font();
    let plain = Theme::default();
    Theme::update(cx, |theme| {
        // What the last theme has set and this one does not.
        theme.radius = plain.radius;
        theme.radius_lg = plain.radius_lg;
        theme.window_radius = plain.window_radius;
        theme.shadow = plain.shadow;
        theme.light_theme = light.clone();
        theme.dark_theme = dark.clone();
        theme.apply_config(if mode.is_dark() { &dark } else { &light });
        // The user has the last word about fonts.
        theme.font_family = SharedString::from(family.to_string());
        theme.font_size = px(size);
        theme.mono_font_family = SharedString::from(code_family.to_string());
        theme.mono_font_size = px(code_size);
    });
}

/// The theme that the settings name for the mode, `None` when there is no such one.
fn chosen(
    settings: &Settings,
    mode: ThemeMode,
    cx: &App,
) -> Option<Rc<ThemeConfig>> {
    let name = if mode.is_dark() {
        settings.window.dark_theme.as_str()
    } else {
        settings.window.light_theme.as_str()
    };
    let theme = ThemeRegistry::global(cx).themes().get(name);
    theme.filter(|theme| theme.mode == mode).cloned()
}

/// The names of the dark or of the light themes, those of the kit first.
pub fn theme_names(is_dark: bool, cx: &App) -> Vec<SharedString> {
    let themes = ThemeRegistry::global(cx).sorted_themes().into_iter();
    let themes = themes.filter(|theme| theme.mode.is_dark() == is_dark);
    themes.map(|theme| theme.name.clone()).collect()
}

/// What is wrong with the themes: files that cannot be read, and names in the settings that no theme has.
pub fn theme_mistakes(cx: &App) -> Vec<String> {
    let settings = &cx.global::<Worn>().0;
    let failed = ThemeRegistry::global(cx).failed_files().iter();
    let failed = failed.map(|it| {
        let name = it.path.file_name().unwrap_or_default().to_string_lossy();
        format!("{name}: {}", it.message)
    });
    if cx.try_global::<Folder>().is_some_and(|it| !it.is_read) {
        return failed.collect();
    }
    let window = &settings.window;
    let named = [
        (ThemeMode::Dark, "dark", &window.dark_theme),
        (ThemeMode::Light, "light", &window.light_theme),
    ];
    let missing = named.into_iter().filter_map(|(mode, kind, name)| {
        let is_missing = chosen(settings, mode, cx).is_none();
        is_missing.then(|| format!("there is no {kind} theme \"{name}\""))
    });
    failed.chain(missing).collect()
}

/// The system has become light or dark.
pub fn system_changed(cx: &mut App) {
    if cx.global::<Worn>().0.window.theme == ThemeChoice::System {
        dress(cx);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use gpui_kit::component::{ActiveTheme, ThemeRegistry};
    use gpui_kit::{App, TestAppContext, px, rgb};
    use serde_json::{Value, json};
    use settings::Settings;

    use super::{theme_mistakes, theme_names, watch_themes, wear};

    fn set(changes: &[(&str, Value)], cx: &mut App) {
        let settings = changes
            .iter()
            .fold(Settings::default(), |all, (key, value)| {
                all.with(key, Some(value)).unwrap()
            });
        wear(&Arc::new(settings), cx);
    }

    #[gpui_kit::test]
    #[expect(clippy::unreadable_literal, reason = "a colour is read as RRGGBB")]
    fn the_window_wears_what_is_set(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            super::init(cx);
            let theme = cx.theme();
            assert_eq!(theme.theme_name().as_ref(), "One Dark");
            assert_eq!(theme.background, rgb(0x282c33).into());
            assert_eq!(theme.link, rgb(0xfcd34d).into());
            assert_eq!((theme.font_size, theme.mono_font_size), (px(16.), px(13.)));

            set(
                &[
                    ("window.theme", json!("light")),
                    ("window.font-size", json!(20)),
                    ("editor.font-family", json!("Fira Code")),
                ],
                cx,
            );
            let theme = cx.theme();
            assert!(!theme.is_dark());
            assert_eq!(theme.theme_name().as_ref(), "Default Light");
            assert_eq!(theme.font_size, px(20.));
            assert_eq!(theme.mono_font_family.as_ref(), "Fira Code");

            // A theme that is not there is told, and another one is in its place.
            set(&[("window.dark-theme", json!("Default Light"))], cx);
            assert_eq!(cx.theme().theme_name().as_ref(), "One Dark");
            let mistakes = theme_mistakes(cx);
            assert_eq!(mistakes, ["there is no dark theme \"Default Light\""]);
            set(&[], cx);
            assert_eq!(theme_mistakes(cx), [] as [std::string::String; 0]);
            assert_eq!(cx.theme().font_size, px(16.));
        });
    }

    #[gpui_kit::test]
    #[expect(clippy::unreadable_literal, reason = "a colour is read as RRGGBB")]
    fn a_theme_in_the_folder_is_used_and_followed(cx: &mut TestAppContext) {
        // The kit watches the folder on a thread of the system.
        cx.executor().allow_parking();
        let folder = std::env::temp_dir()
            .join(format!("aigent-themes-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let write = |colour: &str| {
            let theme = json!({ "name": "Mine", "themes": [{
                "name": "Night", "mode": "dark", "font.size": 40,
                "colors": { "background": colour },
            }]});
            std::fs::write(folder.join("mine.json"), theme.to_string()).unwrap();
        };
        write("#102030");
        std::fs::write(folder.join("broken.json"), "{").unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            super::init(cx);
            watch_themes(folder.clone(), cx);
            set(&[("window.dark-theme", json!("Night"))], cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(theme_names(true, cx).iter().any(|it| it == "Night"));
            assert_eq!(cx.theme().background, rgb(0x102030).into());
            assert_eq!(cx.theme().font_size, px(16.), "the settings say so");
            let mistakes = theme_mistakes(cx);
            assert!(mistakes[0].starts_with("broken.json: "), "{mistakes:?}");
        });

        write("#405060");
        let is_there = |cx: &App| cx.theme().background == rgb(0x405060).into();
        for _ in 0..2_000 {
            if cx.update(|cx| is_there(cx)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            cx.run_until_parked();
        }
        cx.update(|cx| {
            assert!(is_there(cx), "the change was not seen");
            assert!(ThemeRegistry::global(cx).themes().contains_key("Night"));
        });
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
