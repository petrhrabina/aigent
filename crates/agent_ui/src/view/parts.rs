//! What the parts of the panel are made of: buttons, labels, cards.

use std::time::{Duration, Instant};

use floem::{
    AnyView, IntoView, ParentView,
    peniko::Color,
    prelude::Timer,
    reactive::{Effect, RwSignal, SignalGet, SignalTrack, SignalUpdate},
    style::{CursorStyle, Style},
    unit::Angle,
    views::{Button, Decorators, Label, Scroll, Stack, Svg},
};

use tip::Tip;

use super::icons;
use crate::theme::{AgentTheme, ThemeFn};

/// A box around one child, for padding, borders and visibility.
pub(crate) fn wrap(child: impl IntoView + 'static) -> Stack {
    Stack::new().children(child.into_any())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonKind {
    Plain,
    Primary,
    /// No background until hovered; for rows that act as buttons.
    Ghost,
}

pub(crate) fn button_style(
    s: Style,
    theme: &AgentTheme,
    kind: ButtonKind,
    disabled: bool,
) -> Style {
    let (background, foreground) = match kind {
        ButtonKind::Plain => {
            (Some(theme.button_background), theme.button_foreground)
        }
        ButtonKind::Primary => (
            Some(theme.primary_button_background),
            theme.primary_button_foreground,
        ),
        ButtonKind::Ghost => (None, theme.text),
    };
    let hover = theme.hover_background;
    let active = theme.active_background;
    let dim = theme.dim_text;
    let border = theme.border;
    let plain = theme.button_background;
    s.set_disabled(disabled)
        .outline_color(theme.accent)
        .focus_visible(|s| s.outline(2.0))
        .padding_horiz(10.0)
        .padding_vert(4.0)
        .border_radius(6.0)
        .border(if kind == ButtonKind::Ghost { 0.0 } else { 1.0 })
        .border_color(border)
        .color(foreground)
        .selectable(false)
        .cursor(CursorStyle::Pointer)
        .apply_opt(background, |s, background| s.background(background))
        .apply_if(kind != ButtonKind::Primary, |s| {
            s.hover(|s| s.background(hover))
                .active(|s| s.background(active))
        })
        // Dim text is not readable on the primary colour.
        .disabled(|s| {
            s.color(dim)
                .cursor(CursorStyle::Default)
                .apply_if(kind == ButtonKind::Primary, |s| s.background(plain))
        })
}

/// What a button does, shown when the pointer rests on it.
pub(crate) trait Does: Decorators + Sized {
    fn does<S: Into<String>>(
        self,
        what: impl Fn() -> S + 'static,
        theme: &ThemeFn,
    ) -> Self::Intermediate {
        let theme = theme.clone();
        self.tip(move || tip(what().into(), &theme))
    }
}

impl<T: Decorators + Sized> Does for T {}

/// A button with a fixed text that is also its accessible name. `does` says more: what comes of
/// a click.
pub(crate) fn text_button(
    name: &str,
    does: impl Into<String>,
    theme: &ThemeFn,
    kind: ButtonKind,
    disabled: impl Fn() -> bool + 'static,
    action: impl Fn() + 'static,
) -> Button {
    let theme = theme.clone();
    let does = does.into();
    Button::new()
        .children(Label::new(name.to_string()))
        .accessible_label(name)
        .does(move || does.clone(), &theme)
        .on_click(move |_| action())
        .style(move |s| button_style(s, &theme(), kind, disabled()))
}

/// A button that answers the agent, with the digit that does the same.
pub(crate) fn asked_button(
    number: usize,
    name: &str,
    does: String,
    theme: &ThemeFn,
    kind: ButtonKind,
    action: impl Fn() + 'static,
) -> Button {
    let style_theme = theme.clone();
    let digit_theme = theme.clone();
    let digit = Label::new(number.to_string()).style(move |s| {
        let theme = digit_theme();
        s.font_size(theme.small_font_size)
            .apply_if(kind != ButtonKind::Primary, |s| s.color(theme.dim_text))
    });
    Button::new()
        .children((digit, Label::new(name.to_string())))
        .accessible_label(name)
        .does(move || does.clone(), theme)
        .on_click(move |_| action())
        .style(move |s| {
            button_style(s, &style_theme(), kind, false)
                .flex_row()
                .items_center()
                .gap(6.0)
        })
}

pub(crate) fn dim_label(text: impl Into<String>, theme: &ThemeFn) -> Label {
    let theme = theme.clone();
    Label::new(text.into()).style(move |s| {
        let theme = theme();
        s.color(theme.dim_text)
            .font_size(theme.small_font_size)
            .text_wrap()
            .min_width(0.0)
    })
}

pub(crate) fn card_style(s: Style, theme: &AgentTheme) -> Style {
    s.flex_col()
        .width_full()
        .min_width(0.0)
        .padding(8.0)
        .gap(6.0)
        .border(1.0)
        .border_radius(6.0)
        .border_color(theme.border)
        .background(theme.tool_card_background)
}

pub(crate) fn code_block(text: String, theme: &ThemeFn) -> impl IntoView + use<> {
    let theme = theme.clone();
    Label::new(text).style(move |s| {
        let theme = theme();
        s.width_full()
            .min_width(0.0)
            .padding(6.0)
            .border_radius(4.0)
            .background(theme.code_background)
            .color(theme.text)
            .font_size(theme.small_font_size)
            .text_wrap()
            .apply_opt(theme.mono_font_family.clone(), |s, family| {
                s.font_family(family)
            })
    })
}

/// A one-line row that opens something when clicked.
pub(crate) fn link_row(
    text: String,
    name: String,
    theme: &ThemeFn,
    action: impl Fn() + 'static,
) -> floem::AnyView {
    let theme = theme.clone();
    Button::new()
        .children(
            Label::new(text)
                .style(|s| s.min_width(0.0).max_width_full().text_ellipsis()),
        )
        .accessible_label(name.as_str())
        .does(move || name.clone(), &theme)
        .on_click(move |_| action())
        .style(move |s| {
            let theme = theme();
            button_style(s, &theme, ButtonKind::Ghost, false)
                .padding_horiz(4.0)
                .padding_vert(1.0)
                .max_width_full()
                .min_width(0.0)
                .color(theme.accent)
                .font_size(theme.small_font_size)
        })
        .into_any()
}

/// What is shown over a part of the panel that is pointed at.
pub(crate) fn tip(text: String, theme: &ThemeFn) -> Label {
    let theme = theme.clone();
    Label::new(text).style(move |s| {
        let theme = theme();
        s.padding_horiz(10.0)
            .padding_vert(5.0)
            .border(1.0)
            .border_radius(6.0)
            .border_color(theme.border)
            .background(theme.tool_card_background)
            .color(theme.text)
            .font_size(theme.small_font_size)
            .selectable(false)
            .apply_opt(theme.font_family.clone(), |s, family| s.font_family(family))
    })
}

/// A drawing as high as the text, in a colour of the theme.
pub(crate) fn icon(
    svg: impl Fn() -> &'static str + 'static,
    theme: &ThemeFn,
    color: impl Fn(&AgentTheme) -> Color + 'static,
) -> Svg {
    let theme = theme.clone();
    Svg::new(svg).style(move |s| {
        let theme = theme();
        s.size(theme.font_size, theme.font_size)
            .flex_shrink(0.0)
            .color(color(&theme))
    })
}

/// What a click on the line of `what` does.
pub(crate) fn folds(is_open: bool, what: &str) -> String {
    let does = if is_open { "Hide" } else { "Show" };
    format!("{does} {what}")
}

/// The arrow of what opens and closes.
pub(crate) fn chevron(is_open: impl Fn() -> bool + 'static, theme: &ThemeFn) -> Svg {
    let drawing = move || {
        if is_open() {
            icons::OPEN
        } else {
            icons::CLOSED
        }
    };
    icon(drawing, theme, |theme| theme.dim_text)
}

/// A button that is only a drawing. Its name says what it does.
pub(crate) fn icon_button(
    svg: &'static str,
    name: impl Into<String>,
    theme: &ThemeFn,
    action: impl Fn() + 'static,
) -> Button {
    let style_theme = theme.clone();
    let name = name.into();
    Button::new()
        .children(icon(move || svg, theme, |theme| theme.dim_text))
        .accessible_label(name.as_str())
        .does(move || name.clone(), theme)
        .on_click(move |_| action())
        .style(move |s| {
            button_style(s, &style_theme(), ButtonKind::Ghost, false)
                .padding(3.0)
                .flex_shrink(0.0)
        })
}

const SPINNER: &str = r#"<svg width="16" height="16" viewBox="0 0 16 16" xmlns="http://www.w3.org/2000/svg" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M8 2a6 6 0 1 1-6 6"/></svg>"#;

/// How often the spinner turns, and by what part of the circle.
const TURN: (Duration, f64) = (Duration::from_millis(100), 30.0);

/// Shorter work does not tell its time.
const SHORT: Duration = Duration::from_secs(10);

/// What turns while something runs, with the time since `since` once it takes long.
pub(crate) fn spinner(since: Instant, theme: &ThemeFn) -> impl IntoView + use<> {
    let turned = RwSignal::new(0.0);
    let elapsed = RwSignal::new(elapsed_text(since.elapsed()));
    Effect::new(move |_| {
        turned.track();
        Timer::after(TURN.0, move || {
            let text = elapsed_text(since.elapsed());
            // The view may be gone.
            elapsed.try_update(|shown| *shown = text);
            turned.try_update(|turned| *turned = (*turned + TURN.1) % 360.0);
        });
    });
    let time_theme = theme.clone();
    let time = Label::new(move || elapsed.get()).style(move |s| {
        let theme = time_theme();
        s.color(theme.dim_text)
            .font_size(theme.small_font_size)
            .flex_shrink(0.0)
            .apply_if(elapsed.get().is_empty(), |s| s.hide())
    });
    let arc = icon(|| SPINNER, theme, |theme| theme.accent)
        .style(move |s| s.rotate(Angle::Deg(turned.get())));
    Stack::horizontal()
        .children((time, arc))
        .style(|s| s.flex_row().items_center().gap(6.0).flex_shrink(0.0))
}

fn elapsed_text(elapsed: Duration) -> String {
    if elapsed < SHORT {
        return String::new();
    }
    let seconds = elapsed.as_secs();
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
    match (hours, minutes) {
        (0, 0) => format!("{seconds}s"),
        (0, _) => format!("{minutes}m {:02}s", seconds % 60),
        _ => format!("{hours}h {minutes:02}m"),
    }
}

/// `child` in a box that scrolls when it is higher than `height`.
pub(crate) fn low_scroll(child: AnyView, height: f64) -> Scroll {
    Scroll::new(child)
        .style(move |s| s.width_full().min_width(0.0).max_height(height))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::elapsed_text;

    #[test]
    fn the_time_is_told_when_it_is_long() {
        let text = |seconds| elapsed_text(Duration::from_secs(seconds));
        assert_eq!(text(9), "");
        assert_eq!(text(10), "10s");
        assert_eq!(text(65), "1m 05s");
        assert_eq!(text(3720), "1h 02m");
    }
}
