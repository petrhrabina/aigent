use std::{
    rc::Rc,
    sync::{Arc, atomic::AtomicU64},
};

pub use app_types::alert::AlertButton;
use floem::{
    ParentView, View,
    accesskit::Role,
    event::{EventPropagation, listener},
    reactive::{
        Effect, ReadSignal, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith,
    },
    style::{CursorStyle, Style, TextOverflow},
    text::{OverflowWrap, WordBreak},
    ui_events::keyboard::{Key, NamedKey},
    views::editor::listener::Listener,
    views::{Button, Decorators, Label, Stack, Svg},
};

use command::InternalCommand;
use common::CommonData;
use settings::{LapceConfig, color::LapceColor, icon::LapceIcons};
use ui::{
    focus_target::{FocusTarget, FocusTargets, focus_target_view, navigable},
    keyed_stack::keyed_stack,
    widgets::Does,
};

/// Text that takes as many lines as it needs. A word that is too long for one, as a path can be, is
/// broken.
pub fn wrapped(s: Style) -> Style {
    s.text_overflow(TextOverflow::Wrap {
        overflow_wrap: OverflowWrap::Anywhere,
        word_break: WordBreak::Normal,
    })
}

#[derive(Clone)]
pub struct AlertBoxData {
    pub active: RwSignal<bool>,
    pub title: RwSignal<String>,
    pub msg: RwSignal<String>,
    pub buttons: RwSignal<Vec<AlertButton>>,
    pub config: ReadSignal<Arc<LapceConfig>>,
    internal_command: Listener<InternalCommand>,
}

impl AlertBoxData {
    pub fn new(cx: Scope, common: Rc<CommonData>) -> Self {
        let active = cx.create_rw_signal(false);
        let buttons = cx.create_rw_signal(Vec::new());
        // What waits for the answer in a button that was not chosen ends with the question.
        cx.create_effect(move |_| {
            if !active.get() && !buttons.with_untracked(Vec::is_empty) {
                buttons.set(Vec::new());
            }
        });
        Self {
            active,
            title: cx.create_rw_signal("".to_string()),
            msg: cx.create_rw_signal("".to_string()),
            buttons,
            config: common.config,
            internal_command: common.internal_command,
        }
    }

    /// The question ends without an answer.
    fn cancel(&self) {
        // By the command and not by `active` alone: the last command is kept, and with the one
        // that has asked all that waits in its buttons.
        self.internal_command.send(InternalCommand::HideAlert);
    }
}

/// A button that answers the question.
fn answer(
    text: String,
    does: String,
    margin_top: f32,
    config: ReadSignal<Arc<LapceConfig>>,
    on_click: impl Fn() + 'static,
) -> Button {
    Button::new()
        .children(Label::new(text.clone()).style(|s| s.selectable(false)))
        .accessible_label(text)
        .does(move || does.clone(), config)
        .on_click(move |_| on_click())
        .style(move |s| navigable(s, &config.get()))
        .style(move |s| {
            let config = config.get();
            let hovered = config.color(LapceColor::PANEL_HOVERED_BACKGROUND);
            let pressed = config.color(LapceColor::PANEL_HOVERED_ACTIVE_BACKGROUND);
            s.margin_top(margin_top)
                .width_full()
                .justify_center()
                .padding(0.0)
                .font_size((config.ui.font_size() + 1) as f32)
                .line_height(1.6)
                .border(1.0)
                .border_radius(6.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .background(config.color(LapceColor::PANEL_BACKGROUND))
                .color(config.color(LapceColor::EDITOR_FOREGROUND))
                .cursor(CursorStyle::Pointer)
                .hover(|s| s.background(hovered))
                .active(|s| s.background(pressed))
        })
}

pub fn alert_box(
    alert_data: AlertBoxData,
    focus_targets: FocusTargets,
) -> impl View {
    let config = alert_data.config;
    let active = alert_data.active;
    let title = alert_data.title;
    let msg = alert_data.msg;
    let buttons = alert_data.buttons;
    let button_id = AtomicU64::new(0);
    let entered = RwSignal::new(false);
    Effect::new(move |_| {
        if !active.get() {
            entered.set(false);
        }
    });

    Stack::new()
        .children({
            let alert = Stack::new()
                .children({
                    Stack::new()
                        .children((
                            Svg::new(move || {
                                config.get().ui_svg(LapceIcons::WARNING)
                            })
                            .style(move |s| {
                                s.size(50.0, 50.0).color(
                                    config.get().color(LapceColor::LAPCE_WARN),
                                )
                            }),
                            Label::new(move || title.get()).style(move |s| {
                                wrapped(s)
                                    .line_height(1.4)
                                    .margin_top(20.0)
                                    .width_full()
                                    .font_bold()
                                    .font_size(
                                        (config.get().ui.font_size() + 1) as f32,
                                    )
                            }),
                            Label::new(move || msg.get()).style(move |s| {
                                wrapped(s)
                                    .line_height(1.4)
                                    .width_full()
                                    .margin_top(10.0)
                            }),
                            keyed_stack(
                                move || buttons.get(),
                                move |_button| {
                                    button_id.fetch_add(
                                        1,
                                        std::sync::atomic::Ordering::Relaxed,
                                    )
                                },
                                move |button| {
                                    let action = button.action;
                                    answer(
                                        button.text.clone(),
                                        button.text,
                                        10.0,
                                        config,
                                        move || action(),
                                    )
                                },
                            )
                            .style(|s| s.flex_col().width_full().margin_top(10.0)),
                            answer(
                                "Cancel".to_string(),
                                "Close the question and do nothing".to_string(),
                                20.0,
                                config,
                                {
                                    let alert_data = alert_data.clone();
                                    move || alert_data.cancel()
                                },
                            ),
                        ))
                        .style(|s| s.flex_col().items_center().width_full())
                })
                .on_event_stop(listener::PointerDown, |_, _| {})
                .style(move |s| {
                    let config = config.get();
                    s.padding(20.0)
                        .width(250.0)
                        .border(1.0)
                        .border_radius(6.0)
                        .border_color(config.color(LapceColor::LAPCE_BORDER))
                        .color(config.color(LapceColor::EDITOR_FOREGROUND))
                        .background(config.color(LapceColor::PANEL_BACKGROUND))
                });
            focus_target_view(
                alert,
                focus_targets,
                FocusTarget::Alert,
                Role::AlertDialog,
                move || title.get(),
            )
            // Until it has got the focus: from a button that Tab went to, floem moves it only to
            // what Tab can reach. After that Tab goes through the buttons.
            .on_event_cont(listener::FocusGained, move |_, _| entered.set(true))
            .style(move |s| s.apply_if(!entered.get(), |s| s.keyboard_navigable()))
        })
        .on_event_stop(listener::PointerDown, move |_, _| {})
        .on_event(listener::KeyDown, move |_, event| {
            // The same as Cancel.
            if matches!(event.event.key, Key::Named(NamedKey::Escape)) {
                alert_data.cancel();
                EventPropagation::Stop
            } else {
                EventPropagation::Continue
            }
        })
        .style(move |s| {
            s.absolute()
                .size_full()
                .items_center()
                .justify_center()
                .apply_if(!active.get(), |s| s.hide())
                .background(
                    config
                        .get()
                        .color(LapceColor::LAPCE_DROPDOWN_SHADOW)
                        .multiply_alpha(0.5),
                )
        })
        .debug_name("Alert Box")
}
