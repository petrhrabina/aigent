//! The icons of pages.

use settings::icon::LapceIcons;

/// The icon of the application nearest to `name`, a name as Lucide and Tabler have them, or the
/// one of a page. The words of a name go from the thing to its variant: `git-commit`.
pub(crate) fn page_icon(name: Option<&str>) -> &'static str {
    let name = name.unwrap_or_default();
    match name {
        "file-code" | "brackets" => return LapceIcons::SYMBOL_KIND_NAMESPACE,
        "square-terminal" => return LapceIcons::TERMINAL,
        _ => {}
    }
    match name.split('-').next().unwrap_or_default() {
        "alert" | "triangle" => LapceIcons::WARNING,
        "api" | "webhook" | "network" | "sitemap" => {
            LapceIcons::SYMBOL_KIND_INTERFACE
        }
        "bolt" | "zap" | "calendar" | "clock" => LapceIcons::SYMBOL_KIND_EVENT,
        "bug" | "test" | "flask" => LapceIcons::DEBUG,
        "chart" | "table" | "clipboard" | "list" => LapceIcons::SYMBOL_KIND_ENUM,
        "code" | "braces" => LapceIcons::SYMBOL_KIND_NAMESPACE,
        "command" | "keyboard" => LapceIcons::KEYBOARD,
        "compass" | "search" => LapceIcons::SEARCH,
        "database" | "server" | "layers" | "stack" => LapceIcons::SYMBOL_KIND_STRUCT,
        "folder" => LapceIcons::DIRECTORY_CLOSED,
        "git" => LapceIcons::SCM,
        "key" | "lock" | "shield" => LapceIcons::SYMBOL_KIND_KEY,
        "lightbulb" | "bulb" => LapceIcons::LIGHTBULB,
        "link" => LapceIcons::LINK,
        "package" | "plug" | "puzzle" | "box" => LapceIcons::EXTENSIONS,
        "palette" => LapceIcons::SYMBOL_COLOR,
        "play" | "rocket" => LapceIcons::START,
        "route" => LapceIcons::SYMBOL_KIND_METHOD,
        "settings" | "gear" | "wrench" => LapceIcons::SETTINGS,
        "terminal" => LapceIcons::TERMINAL,
        _ => LapceIcons::FILE,
    }
}

#[cfg(test)]
mod tests {
    use settings::icon::LapceIcons;

    use super::page_icon;

    #[test]
    fn the_nearest_icon_is_taken() {
        for (name, icon) in [
            (Some("git-pull-request"), LapceIcons::SCM),
            (Some("shield-lock"), LapceIcons::SYMBOL_KIND_KEY),
            (Some("plug-connected"), LapceIcons::EXTENSIONS),
            (Some("terminal"), LapceIcons::TERMINAL),
            (Some("no-such-icon"), LapceIcons::FILE),
            (None, LapceIcons::FILE),
        ] {
            assert_eq!(page_icon(name), icon, "{name:?}");
        }
    }
}
