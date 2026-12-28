use std::{rc::Rc, sync::Arc, time::Duration};

use floem::{
    IntoView, ParentView, View,
    accesskit::{Role, Toggled},
    event::listener,
    peniko::Color,
    reactive::{ReadSignal, SignalGet},
    style::{CursorStyle, Style, Transition},
    text::TextBoxEdge,
    views::{Decorators, Label, Stack, Svg, Tooltip},
};
use settings::{LapceConfig, color::LapceColor};
use tip::Tip;

pub fn scroll_handle_style(s: Style, config: &LapceConfig) -> Style {
    let lit = config
        .color(LapceColor::EDITOR_FOREGROUND)
        .multiply_alpha(0.5);
    s.background(config.color(LapceColor::LAPCE_SCROLL_BAR))
        .border_radius(4.0)
        .transition_background(Transition::ease_in_out(Duration::from_millis(300)))
        .hover(|s| s.background(lit))
        .active(|s| s.background(lit))
}

pub fn not_clickable_icon<S: std::fmt::Display + 'static>(
    icon: impl Fn() -> &'static str + 'static,
    active_fn: impl Fn() -> bool + 'static,
    disabled_fn: impl Fn() -> bool + 'static + Copy,
    tooltip_: impl Fn() -> S + 'static + Clone,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    tooltip_label(
        config,
        clickable_icon_base(
            icon,
            None::<Box<dyn Fn()>>,
            active_fn,
            disabled_fn,
            config,
        ),
        tooltip_,
    )
    .debug_name("Not Clickable Icon")
}

pub fn clickable_icon<S: std::fmt::Display + 'static>(
    icon: impl Fn() -> &'static str + 'static,
    on_click: impl Fn() + 'static,
    active_fn: impl Fn() -> bool + 'static,
    disabled_fn: impl Fn() -> bool + 'static + Copy,
    tooltip_: impl Fn() -> S + 'static + Clone,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    clickable_icon_with_state(
        icon,
        on_click,
        active_fn,
        disabled_fn,
        tooltip_,
        |_| {},
        config,
    )
}

/// A [`clickable_icon`] whose button node also takes `state`, such as toggled or selected.
pub fn clickable_icon_with_state<S: std::fmt::Display + 'static>(
    icon: impl Fn() -> &'static str + 'static,
    on_click: impl Fn() + 'static,
    active_fn: impl Fn() -> bool + 'static,
    disabled_fn: impl Fn() -> bool + 'static + Copy,
    tooltip_: impl Fn() -> S + 'static + Clone,
    state: impl Fn(&mut floem::accesskit::Node) + 'static,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let name = tooltip_.clone();
    tooltip_label(
        config,
        clickable_icon_base(icon, Some(on_click), active_fn, disabled_fn, config)
            .semantics(move |node| {
                node.set_role(Role::Button);
                node.set_label(name().to_string());
                state(node);
            }),
        tooltip_,
    )
}

pub fn clickable_icon_base(
    icon: impl Fn() -> &'static str + 'static,
    on_click: Option<impl Fn() + 'static>,
    active_fn: impl Fn() -> bool + 'static,
    disabled_fn: impl Fn() -> bool + 'static + Copy,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    let view = Stack::new()
        .children(
            Svg::new(move || config.get().ui_svg(icon()))
                .style(move |s| {
                    let config = config.get();
                    let size = config.ui.icon_size() as f32;
                    s.size(size, size)
                        .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
                        .disabled(|s| {
                            s.color(config.color(LapceColor::LAPCE_ICON_INACTIVE))
                                .cursor(CursorStyle::Default)
                        })
                })
                .style(move |s| s.set_disabled(disabled_fn())),
        )
        .style(move |s| s.set_disabled(disabled_fn()))
        .style(move |s| {
            let config = config.get();
            s.padding(4.0)
                .border_radius(6.0)
                .border(1.0)
                .border_color(Color::TRANSPARENT)
                .apply_if(active_fn(), |s| {
                    s.border_color(config.color(LapceColor::EDITOR_CARET))
                })
                .hover(|s| {
                    s.cursor(CursorStyle::Pointer).background(
                        config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                    )
                })
                .active(|s| {
                    s.background(
                        config.color(LapceColor::PANEL_HOVERED_ACTIVE_BACKGROUND),
                    )
                })
        });

    if let Some(on_click) = on_click {
        view.on_event_stop(listener::Click, move |_, _| {
            on_click();
        })
    } else {
        view
    }
}

/// What a button does, shown when the pointer rests on it.
pub trait Does: Decorators + Sized {
    fn does<S: std::fmt::Display + 'static>(
        self,
        what: impl Fn() -> S + 'static,
        config: ReadSignal<Arc<LapceConfig>>,
    ) -> Self::Intermediate {
        self.tip(move || {
            let label = Label::new(what().to_string());
            tooltip_tip(config, label.style(|s| s.selectable(false)))
        })
    }
}

impl<T: Decorators + Sized> Does for T {}

/// A tooltip with a label inside.
///
/// When styling an element that has the tooltip, it will style the child rather than the tooltip
/// label.
pub fn tooltip_label<S: std::fmt::Display + 'static, V: View + 'static>(
    config: ReadSignal<Arc<LapceConfig>>,
    child: V,
    text: impl Fn() -> S + 'static + Clone,
) -> impl View {
    Tooltip::new(child, move || {
        tooltip_tip(
            config,
            Label::new(text.clone()).style(move |s| s.selectable(false)),
        )
    })
}

pub fn tooltip_tip<V: View + 'static>(
    config: ReadSignal<Arc<LapceConfig>>,
    child: V,
) -> impl IntoView {
    Stack::new().children(child).style(move |s| {
        let config = config.get();
        s.padding_horiz(10.0)
            .padding_vert(5.0)
            .font_size(config.ui.font_size() as f32)
            .font_family(config.ui.font_family.clone())
            .text_center_edge(TextBoxEdge::Cap)
            .color(config.color(LapceColor::TOOLTIP_FOREGROUND))
            .background(config.color(LapceColor::TOOLTIP_BACKGROUND))
            .border(1)
            .border_radius(6)
            .border_color(config.color(LapceColor::LAPCE_BORDER))
            .box_shadow_blur(3.0)
            .box_shadow_color(config.color(LapceColor::LAPCE_DROPDOWN_SHADOW))
            .margin_left(0.0)
            .margin_top(4.0)
    })
}

pub fn checkbox(
    checked: impl Fn() -> bool + 'static,
    config: ReadSignal<Arc<LapceConfig>>,
) -> impl View {
    const CHECKBOX_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-2 -2 16 16"><polygon points="5.19,11.83 0.18,7.44 1.82,5.56 4.81,8.17 10,1.25 12,2.75" /></svg>"#;
    let checked = Rc::new(checked);
    let svg_checked = checked.clone();
    let svg_str = move || if svg_checked() { CHECKBOX_SVG } else { "" }.to_string();

    Svg::new(svg_str)
        .semantics(move |node| {
            node.set_role(Role::CheckBox);
            node.set_toggled(if checked() {
                Toggled::True
            } else {
                Toggled::False
            });
        })
        .style(move |s| {
            let config = config.get();
            let size = config.ui.font_size() as f32;
            let color = config.color(LapceColor::EDITOR_FOREGROUND);

            s.min_width(size)
                .size(size, size)
                .color(color)
                .border_color(color)
                .border(1.)
                .border_radius(2.)
        })
}
