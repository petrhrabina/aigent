//! An icon by the name that the user has written.

use gpui_kit::App;
use gpui_kit::component::{Icon, IconName};

/// The icon of Lucide with this name, such as `receipt`. In place of one that does not exist there is
/// `other`.
pub fn icon_named(name: Option<&str>, other: IconName, cx: &App) -> Icon {
    let path = name.map(|name| format!("icons/{name}.svg"));
    let known = path.filter(|path| {
        // An error is only that there is no such file.
        let found = cx.asset_source().load(path);
        found.is_ok_and(|it| it.is_some())
    });
    match known {
        Some(path) => Icon::empty().path(path),
        None => Icon::new(other),
    }
}
