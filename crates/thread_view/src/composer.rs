//! The bottom of a conversation: the question about a permission, the queue, the message and the
//! options of Claude.

use domain::{
    Chat, ChatOptions, ContextUse, Effort, Mode, Model, PermissionRequest, ThreadId,
};
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Escape, Textarea},
    menu::{DropdownMenu, PopupMenuItem},
    progress::Progress,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ui::{message, short_number};

use crate::ThreadView;

impl ThreadView {
    pub(crate) fn composer(
        &self,
        thread: &ThreadId,
        chat: &Chat,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_busy = self.is_working || chat.request.is_some();
        v_flex()
            .w_full()
            .flex_shrink_0()
            .gap_2()
            .on_action(cx.listener(move |this, _: &Escape, _, cx| {
                if is_busy {
                    this.stop(cx);
                } else {
                    cx.propagate();
                }
            }))
            .children(
                chat.request
                    .as_ref()
                    .map(|request| self.permission(thread, request, cx)),
            )
            .children(
                (!chat.queue.is_empty())
                    .then(|| self.queue(&chat.queue, is_busy, cx)),
            )
            .child(
                v_flex()
                    .w_full()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
                    .overflow_hidden()
                    .child(context_bar(chat.context, cx))
                    .child(
                        Textarea::new(&self.input)
                            .appearance(false)
                            .bordered(false)
                            .aria_label("Message"),
                    )
                    .child(self.toolbar(thread, chat.options, is_busy, cx)),
            )
    }

    /// The mode is on the left, the model, the effort and the send button on the right.
    fn toolbar(
        &self,
        thread: &ThreadId,
        options: ChatOptions,
        is_busy: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let has_text = !self.input.read(cx).value().trim().is_empty();
        h_flex()
            .w_full()
            .justify_between()
            .p_2()
            .child(self.choice(
                thread,
                ("mode", "Mode", Anchor::BottomLeft),
                None,
                (Mode::ALL, options.mode, Mode::name),
                move |mode| ChatOptions { mode, ..options },
            ))
            .child(
                h_flex()
                    .gap_1()
                    .child(self.choice(
                        thread,
                        ("model", "Model", Anchor::BottomRight),
                        None,
                        (Model::ALL, options.model, Model::name),
                        move |model| ChatOptions { model, ..options },
                    ))
                    .child(self.choice(
                        thread,
                        ("effort", "Effort", Anchor::BottomRight),
                        Some(Icon::new(assets::IconName::Lightbulb)),
                        (Effort::ALL, options.effort, Effort::name),
                        move |effort| ChatOptions { effort, ..options },
                    ))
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
                                .when(has_text, |this| this.primary())
                                .icon(assets::IconName::SendHorizontal)
                                .tooltip(if is_busy {
                                    "Send after this answer (Enter)"
                                } else {
                                    "Send (Enter)"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.send(window, cx);
                                })),
                        )
                    }),
            )
    }

    /// A button with a menu of one option of Claude.
    fn choice<T: Copy + PartialEq + 'static>(
        &self,
        thread: &ThreadId,
        (id, tooltip, anchor): (&'static str, &'static str, Anchor),
        icon: Option<Icon>,
        (all, current, name): (&'static [T], T, fn(T) -> &'static str),
        select: impl Fn(T) -> ChatOptions + Copy + 'static,
    ) -> AnyElement {
        let (state, thread) = (self.state.clone(), thread.clone());
        Button::new(id)
            .small()
            .ghost()
            .when_some(icon, |this, icon| this.icon(icon))
            .label(name(current))
            .tooltip(tooltip)
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(anchor, move |menu, _, _| {
                all.iter().fold(menu, |menu, &item| {
                    let (state, thread) = (state.clone(), thread.clone());
                    menu.item(
                        PopupMenuItem::new(name(item))
                            .checked(item == current)
                            .on_click(move |_, _, cx| {
                                state.update(cx, |state, cx| {
                                    state.set_chat_options(
                                        thread.clone(),
                                        select(item),
                                        cx,
                                    );
                                });
                            }),
                    )
                })
            })
            .into_any_element()
    }

    /// The question of Claude whether it may run a command.
    fn permission(
        &self,
        thread: &ThreadId,
        request: &PermissionRequest,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let answer = |is_allowed: bool| {
            let (state, thread) = (self.state.clone(), thread.clone());
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                state.update(cx, |state, cx| {
                    state.answer_permission(thread.clone(), is_allowed, cx);
                });
            }
        };
        card(cx)
            .child(
                v_flex()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .child(
                        div()
                            .text_sm()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(request.command.clone()),
                    )
                    .child(message(
                        format!("Working directory: {}", request.cwd.display()),
                        cx,
                    )),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .p_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("allow")
                            .small()
                            .outline()
                            .icon(
                                Icon::new(IconName::Check)
                                    .text_color(cx.theme().success),
                            )
                            .label("Yes")
                            .on_click(answer(true)),
                    )
                    .child(
                        Button::new("reject")
                            .small()
                            .outline()
                            .icon(
                                Icon::new(IconName::Close)
                                    .text_color(cx.theme().danger),
                            )
                            .label("No")
                            .on_click(answer(false)),
                    )
                    .child(
                        Button::new("cancel-turn")
                            .small()
                            .outline()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
                    ),
            )
    }

    /// The messages that wait for the end of the answer.
    fn queue(
        &self,
        queue: &[String],
        is_busy: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let title = if is_busy {
            "Queued, sent after this answer"
        } else {
            "Queued, sent after your next message"
        };
        card(cx)
            .px_3()
            .py_2()
            .gap_1()
            .child(message(title, cx))
            .children(queue.iter().enumerate().map(|(ix, text)| {
                h_flex()
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().truncate().text_sm().child(
                            text.lines().next().unwrap_or_default().to_string(),
                        ),
                    )
                    .child(
                        Button::new(("edit-queued", ix))
                            .xsmall()
                            .ghost()
                            .icon(assets::IconName::Pencil)
                            .tooltip("Take back and edit")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.take_queued(ix, window, cx);
                            })),
                    )
            }))
    }
}

fn card(cx: &App) -> Div {
    v_flex()
        .w_full()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().muted)
}

/// A thin bar that shows how full the context is, the numbers are in the tooltip.
fn context_bar(context: ContextUse, cx: &App) -> impl IntoElement + use<> {
    let percent = context.used as f32 / context.max.max(1) as f32 * 100.;
    let color = match percent {
        100.0.. => cx.theme().danger,
        80.0.. => cx.theme().warning,
        _ => cx.theme().info,
    };
    let text = format!(
        "Context: {} / {} tokens ({percent:.0}%)",
        short_number(context.used),
        short_number(context.max)
    );
    div()
        .id("context")
        .w_full()
        .px_3()
        .pt_2()
        .child(
            Progress::new("context-bar")
                .xsmall()
                .color(color)
                .value(percent),
        )
        .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
}
