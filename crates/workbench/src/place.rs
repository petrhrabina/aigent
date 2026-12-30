//! Where the window is on the screen, and where it opens after the next start.

use app_state::WindowPlace;
use gpui_kit::{
    App, Bounds, DisplayId, Pixels, Size, Window, WindowBounds, point, px, size,
};

/// The size of the first window. A screen that is smaller makes it smaller.
const DEFAULT: Size<Pixels> = size(px(1440.), px(900.));

/// A smaller size does not come from the user, but from a broken record.
const SMALLEST: Size<Pixels> = size(px(200.), px(150.));

/// This much of the top edge has to be on the screen, or the window could not be moved back.
const GRIP: Size<Pixels> = size(px(100.), px(20.));

/// The place of the window as it is now. A window over the full screen has that to which it returns.
pub(crate) fn place_of(window: &Window, cx: &App) -> WindowPlace {
    let now = window.window_bounds();
    let Bounds { origin, size } = now.get_bounds();
    let display = window.display(cx).and_then(|display| {
        let uuid = display.uuid();
        uuid.inspect_err(|error| {
            tracing::warn!("the display of the window is not known: {error:#}");
        })
        .ok()
    });
    WindowPlace {
        display: display.map(|uuid| uuid.to_string()),
        x: origin.x.into(),
        y: origin.y.into(),
        width: size.width.into(),
        height: size.height.into(),
        is_fullscreen: matches!(now, WindowBounds::Fullscreen(_)),
    }
}

/// The display and the place on it for a new window. One whose display is gone, or that would be out
/// of it, is in the middle.
pub(crate) fn bounds_for(
    place: Option<&WindowPlace>,
    cx: &App,
) -> (Option<DisplayId>, WindowBounds) {
    let Some(place) = place else {
        return (None, WindowBounds::centered(None, DEFAULT, cx));
    };
    let mut wanted = size(px(place.width), px(place.height));
    if wanted.width < SMALLEST.width || wanted.height < SMALLEST.height {
        tracing::warn!(?place, "the saved size of the window is broken");
        wanted = DEFAULT;
    }
    let mut displays = cx.displays().into_iter();
    let display = displays.find(|display| {
        // One that does not know its UUID is not the one.
        let uuid = display.uuid().map(|uuid| uuid.to_string());
        uuid.is_ok_and(|uuid| Some(uuid) == place.display)
    });
    let id = display.as_ref().map(|display| display.id());
    let origin = point(px(place.x), px(place.y));
    let is_reachable = display.is_some_and(|display| {
        let top = Bounds::new(origin, size(wanted.width, GRIP.height));
        let seen = top.intersect(&display.visible_bounds()).size;
        seen.width >= GRIP.width && seen.height >= GRIP.height
    });
    let bounds = if is_reachable {
        Bounds::new(origin, wanted)
    } else {
        Bounds::centered(id, wanted, cx)
    };
    let bounds = if place.is_fullscreen {
        WindowBounds::Fullscreen(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    (id, bounds)
}
