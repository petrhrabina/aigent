//! The colours of the application: One Dark, links have the yellow of the user's settings.

use std::io;

use gpui_kit::App;
use gpui_kit::component::{Theme, ThemeMode, ThemeRegistry};

const NAME: &str = "One Dark";
const ONE_DARK: &str = include_str!("../themes/one-dark.json");

/// Turns the theme on in the whole application. Is called after `gpui_kit::init`.
pub fn apply_theme(cx: &mut App) {
    let loaded = ThemeRegistry::global_mut(cx)
        .load_themes_from_str(ONE_DARK)
        .map_err(io::Error::other);
    if let Err(error) = &loaded {
        tracing::error!(
            error = error as &dyn std::error::Error,
            "the theme cannot be loaded"
        );
    }

    Theme::change(ThemeMode::Dark, None, cx);
    let theme = ThemeRegistry::global(cx).themes().get(NAME).cloned();
    if let Some(theme) = theme {
        Theme::global_mut(cx).dark_theme = theme;
        // For the second time, so that the colours are loaded from the theme that has just been
        // changed.
        Theme::change(ThemeMode::Dark, None, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::ActiveTheme;
    use gpui_kit::{TestAppContext, rgb};

    #[gpui_kit::test]
    fn one_dark_is_used(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            super::apply_theme(cx);
            assert_eq!(cx.theme().theme_name().as_ref(), "One Dark");
            assert_eq!(cx.theme().background, rgb(0x282c33).into());
            assert_eq!(cx.theme().link, rgb(0xfcd34d).into());
        });
    }
}
