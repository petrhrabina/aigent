//! The bottom of a conversation: what Claude asks, the queue, the message and the options of Claude.

use crate::state::change;
use gpui_kit::component::{
    ActiveTheme, Icon, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Escape, Textarea},
    menu::{DropdownMenu, PopupMenuItem},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Action, Anchor, AnyElement, App, Context, Div, Focusable, InteractiveElement,
    IntoElement, ParentElement, Styled, TestSupportExt, actions, assets, div,
};
use thread::{
    Chat, ChatOption, ChatOptions, ClaudeState, Error, Mode, Model, SendMode,
    ThreadId,
};
use ui::{failed, message};

use crate::{ThreadView, context};

/// Where the keys for the message work: in the field that it is written in.
const CONTEXT: &str = "ThreadMessage";

actions!(
    thread,
    [
        /// Sends the message into the turn that runs, Claude reads it after the next step.
        SendNow,
        /// Sends the message when Claude has done all and wants nothing.
        SendToQueue,
    ]
);

/// One item of a menu with the options of Claude.
struct Choice {
    name: String,
    description: String,
    is_chosen: bool,
    option: ChatOption,
}

impl ThreadView {
    pub(crate) fn composer(
        &self,
        thread: &ThreadId,
        chat: &Chat,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_busy = self.is_working || !chat.requests.is_empty();
        // In sight all the time: Claude changes files or runs commands without a question.
        let border = if chat.options.mode.is_free() {
            cx.theme().warning
        } else {
            cx.theme().border
        };
        v_flex()
            .w_full()
            // Only what Claude asks gives way in a low window, the message stays in sight.
            .min_h_0()
            .gap_2()
            .on_action(cx.listener(move |this, _: &Escape, _, cx| {
                if is_busy {
                    this.stop(cx);
                } else {
                    cx.propagate();
                }
            }))
            .children(self.claude_state(thread, &chat.claude, cx))
            .children(
                chat.note
                    .as_ref()
                    .map(|note| warning("claude-note", note, cx)),
            )
            .children(self.request.clone())
            .children(
                (!chat.queue.messages.is_empty())
                    .then(|| Self::queue(chat, is_busy, cx)),
            )
            .child(
                v_flex()
                    .key_context(CONTEXT)
                    .on_action(cx.listener(|this, _: &SendNow, window, cx| {
                        this.send(SendMode::Now, window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &SendToQueue, window, cx| {
                        this.send(SendMode::WhenDone, window, cx);
                    }))
                    .w_full()
                    .flex_shrink_0()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(border)
                    .bg(cx.theme().secondary)
                    .overflow_hidden()
                    .children(
                        chat.context.as_ref().and_then(|it| context::bar(it, cx)),
                    )
                    .child(
                        Textarea::new(&self.input)
                            .appearance(false)
                            .bordered(false)
                            .aria_label("Message"),
                    )
                    .child(self.toolbar(thread, chat, is_busy, cx)),
            )
    }

    /// The mode is on the left, the context, the model, the effort and the send button on the right.
    fn toolbar(
        &self,
        thread: &ThreadId,
        chat: &Chat,
        is_busy: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let has_text = !self.input.read(cx).value().trim().is_empty();
        let options = &chat.options;
        let model = model_of(options, &chat.models);
        let is_starting = chat.claude == ClaudeState::Starting;
        h_flex()
            .w_full()
            // In a narrow panel the right side goes below, the send button must not be out of it.
            .flex_wrap()
            .justify_between()
            .gap_1()
            .p_2()
            .child(
                h_flex()
                    .gap_1()
                    .child(self.mode(thread, options.mode, model, cx))
                    .children(is_starting.then(|| message("Starting…", cx))),
            )
            .child(
                h_flex()
                    .ml_auto()
                    .gap_1()
                    .children(
                        chat.context.as_ref().map(|it| context::number(it, cx)),
                    )
                    .child(self.model(thread, options, chat))
                    .children(self.effort(thread, options, model))
                    .when(is_busy, |this| {
                        this.child(
                            Button::new("stop-thread")
                                .small()
                                .danger()
                                .icon(assets::IconName::Square)
                                .tooltip("Stop (Escape)")
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.stop(cx)),
                                ),
                        )
                    })
                    // While Claude works the button is an extra one, so it is shown only with a
                    // text.
                    .when(!is_busy || has_text, |this| {
                        this.child(
                            Button::new("send-message")
                                .small()
                                .when(has_text, ButtonVariants::primary)
                                .icon(assets::IconName::SendHorizontal)
                                .tooltip(if is_busy {
                                    "Send after this turn (Enter)"
                                } else {
                                    "Send (Enter)"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.send(SendMode::AfterTurn, window, cx);
                                })),
                        )
                        .child(self.ways_to_send(cx))
                    }),
            )
    }

    /// The menu with all the ways to send the message and their keys.
    fn ways_to_send(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity().downgrade();
        let field = self.input.focus_handle(cx);
        Button::new("ways-to-send")
            .small()
            .ghost()
            .icon(assets::IconName::ChevronDown)
            .tooltip("Choose when Claude gets the message")
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                let way = |name: &'static str, about: &'static str| {
                    PopupMenuItem::element(move |_, cx| {
                        v_flex().py_1().child(name).child(message(about, cx))
                    })
                    .accessibility_label(name)
                };
                let by_key = |item: PopupMenuItem, action: Box<dyn Action>| {
                    item.action(action)
                };
                let view = view.clone();
                menu.action_context(field.clone())
                    .item(
                        way(
                            "Send",
                            "After this turn, in one message with the others (Enter)",
                        )
                        .on_click(move |_, window, cx| {
                            let sent = view.update(cx, |this, cx| {
                                this.send(SendMode::AfterTurn, window, cx);
                            });
                            if let Err(error) = sent {
                                tracing::warn!(%error, "the panel of the message is gone");
                            }
                        }),
                    )
                    .item(by_key(
                        way(
                            "Send now",
                            "After the next step of Claude, which goes on with its turn",
                        ),
                        Box::new(SendNow),
                    ))
                    .item(by_key(
                        way(
                            "Send to queue",
                            "When all is done, also in the background, one after another",
                        ),
                        Box::new(SendToQueue),
                    ))
            })
    }

    fn mode(
        &self,
        thread: &ThreadId,
        mode: Mode,
        model: Option<&Model>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let has_auto = model.is_some_and(|it| it.has_auto);
        let offered = Mode::OFFERED.into_iter();
        let offered =
            offered.filter(|it| *it != Mode::Auto || has_auto || mode == Mode::Auto);
        let choices = offered.map(|it| Choice {
            name: it.name().to_string(),
            description: it.description().to_string(),
            is_chosen: it == mode,
            option: ChatOption::Mode(it),
        });
        let button = Button::new("mode")
            .label(mode.name())
            .tooltip(format!("{}: {}", mode.name(), mode.description()))
            .when(mode.is_free(), |this| {
                this.icon(
                    Icon::new(assets::IconName::TriangleAlert)
                        .text_color(cx.theme().warning),
                )
                .text_color(cx.theme().warning)
            });
        self.menu(button, thread, choices.collect(), Anchor::BottomLeft)
    }

    fn model(
        &self,
        thread: &ThreadId,
        options: &ChatOptions,
        chat: &Chat,
    ) -> impl IntoElement + use<> {
        let chosen = options.model.as_deref().unwrap_or(Model::DEFAULT);
        let known = chat.models.iter().find(|it| it.value == chosen);
        let name = known.map_or(chosen, |it| short(&it.name));
        let name = match chosen {
            Model::DEFAULT => "Default".to_string(),
            _ => name.to_string(),
        };
        let does = match (known, chat.models.is_empty()) {
            (Some(model), _) => format!("Model: {}", model.description),
            (None, true) => {
                "Model: Claude says what there is when it starts".to_string()
            }
            (None, false) => format!("Model: {chosen}"),
        };
        let choices = chat.models.iter().map(|it| Choice {
            name: it.name.clone(),
            description: it.description.clone(),
            is_chosen: it.value == chosen,
            option: ChatOption::Model(
                (it.value != Model::DEFAULT).then(|| it.value.clone()),
            ),
        });
        let button = Button::new("model").label(name).tooltip(does);
        self.menu(button, thread, choices.collect(), Anchor::BottomRight)
    }

    /// `None` when the model has no efforts to choose from.
    fn effort(
        &self,
        thread: &ThreadId,
        options: &ChatOptions,
        model: Option<&Model>,
    ) -> Option<impl IntoElement + use<>> {
        let efforts = &model.filter(|it| !it.efforts.is_empty())?.efforts;
        let own = Choice {
            name: "Default".to_string(),
            description: "As the model or the settings of Claude Code say"
                .to_string(),
            is_chosen: options.effort.is_none(),
            option: ChatOption::Effort(None),
        };
        let choices = efforts.iter().map(|it| Choice {
            name: effort_name(it),
            description: String::new(),
            is_chosen: options.effort.as_ref() == Some(it),
            option: ChatOption::Effort(Some(it.clone())),
        });
        let choices = std::iter::once(own).chain(choices).collect();
        let name = options.effort.as_deref();
        let button = Button::new("effort")
            .icon(Icon::new(assets::IconName::Lightbulb))
            .label(name.map_or("Default".to_string(), effort_name))
            .tooltip("Effort: how much Claude thinks");
        Some(self.menu(button, thread, choices, Anchor::BottomRight))
    }

    /// A button with a menu of one option of Claude.
    fn menu(
        &self,
        button: Button,
        thread: &ThreadId,
        choices: Vec<Choice>,
        anchor: Anchor,
    ) -> impl IntoElement + use<> {
        let (state, thread) = (self.state.clone(), thread.clone());
        button
            .small()
            .ghost()
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(anchor, move |menu, _, _| {
                choices.iter().fold(menu, |menu, choice| {
                    let (state, thread) = (state.clone(), thread.clone());
                    let option = choice.option.clone();
                    let (name, about) =
                        (choice.name.clone(), choice.description.clone());
                    let item = PopupMenuItem::element(move |_, cx| {
                        v_flex()
                            .py_1()
                            .child(name.clone())
                            .when(!about.is_empty(), |this| {
                                this.child(message(about.clone(), cx))
                            })
                    });
                    menu.item(
                        item.accessibility_label(choice.name.clone())
                            .checked(choice.is_chosen)
                            .on_click(move |_, _, cx| {
                                change(&state, cx, |it, cx| {
                                    it.choose(thread.clone(), option.clone(), cx);
                                });
                            }),
                    )
                })
            })
    }

    /// What the user should know about the Claude of the thread: that it did not start and why, or that
    /// something holds it.
    fn claude_state(
        &self,
        thread: &ThreadId,
        claude: &ClaudeState,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        match claude {
            ClaudeState::Off | ClaudeState::Starting | ClaudeState::Ready => None,
            ClaudeState::Held(why) => Some(warning("claude-held", why, cx)),
            ClaudeState::Failed(error) => Some(self.not_started(thread, error)),
        }
    }

    fn not_started(&self, thread: &ThreadId, error: &Error) -> AnyElement {
        let (state, thread) = (self.state.clone(), thread.clone());
        failed("retry-claude", error, move |_, _, cx| {
            change(&state, cx, |it, cx| it.start(thread.clone(), cx));
        })
    }
}

fn model_of<'a>(options: &ChatOptions, models: &'a [Model]) -> Option<&'a Model> {
    let chosen = options.model.as_deref().unwrap_or(Model::DEFAULT);
    models.iter().find(|it| it.value == chosen)
}

/// The name without a remark in brackets, such as that it is recommended.
fn short(name: &str) -> &str {
    name.split(" (").next().unwrap_or(name)
}

fn effort_name(effort: &str) -> String {
    match effort {
        "xhigh" => "Extra high".to_string(),
        effort => {
            let mut letters = effort.chars();
            let first = letters.next().map(|it| it.to_uppercase().to_string());
            first.unwrap_or_default() + letters.as_str()
        }
    }
}

/// Something about the Claude of the thread that the user should not miss.
fn warning(id: &'static str, text: &str, cx: &App) -> AnyElement {
    h_flex()
        .id(id)
        .test_support()
        .gap_2()
        .items_start()
        .text_color(cx.theme().warning)
        .child(Icon::new(assets::IconName::TriangleAlert).xsmall().mt_1())
        .child(
            div()
                .min_w_0()
                .flex_1()
                .child(message(text.to_string(), cx)),
        )
        .into_any_element()
}

pub(crate) fn card(cx: &App) -> Div {
    v_flex()
        .w_full()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().muted)
}

#[cfg(test)]
mod tests {
    use super::{effort_name, short};

    #[test]
    fn names_from_claude_are_made_short_for_a_button() {
        assert_eq!(short("Default (recommended)"), "Default");
        assert_eq!(short("Opus"), "Opus");
        assert_eq!(effort_name("low"), "Low");
        assert_eq!(effort_name("xhigh"), "Extra high");
        assert_eq!(effort_name(""), "");
    }
}
