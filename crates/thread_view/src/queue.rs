//! The messages that wait until they can be sent, above the field they were written in.

use gpui_kit::component::{
    Icon, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Context, Div, InteractiveElement, IntoElement, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, TestSupportExt, assets, div, px,
};
use thread::{Chat, Hold, Queued, SendMode, Threads};
use ui::message;

use crate::ThreadView;
use crate::composer::card;

/// How high the messages can be, more of them scroll.
const HEIGHT: Pixels = px(140.);

impl ThreadView {
    /// A message with what can be done with it.
    fn queued_row(
        ix: usize,
        queued: &Queued,
        chat: &Chat,
        is_busy: bool,
        cx: &Context<Self>,
    ) -> Div {
        let id = queued.id;
        let first = queued.text.lines().next().unwrap_or_default();
        let button = |name, icon, does: &'static str| {
            Button::new((name, ix))
                .xsmall()
                .ghost()
                .icon(Icon::new(icon))
                .tooltip(does)
        };
        let way = match queued.mode {
            SendMode::Now => "Now",
            SendMode::AfterTurn => "Send",
            SendMode::WhenDone => "Queue",
        };
        let hold = chat.queue.waits_for(queued, &chat.moment);
        let hold = hold.map_or_else(|| "It is being sent".to_string(), words);
        // One that is sent now already has nothing to gain by it, only after a stop.
        let can_hurry = !queued.is_given()
            && (queued.mode != SendMode::Now || chat.queue.held.is_some());
        h_flex()
            .gap_1()
            .child(
                div()
                    .id(("queued-way", ix))
                    .test_support()
                    .flex_shrink_0()
                    .child(message(way, cx))
                    .tooltip(move |window, cx| {
                        Tooltip::new(hold.clone()).build(window, cx)
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .child(first.to_string()),
            )
            .when(chat.queue.can_raise(ix), |this| {
                this.child(
                    button(
                        "raise-queued",
                        assets::IconName::ArrowUp,
                        "Send it before the one above",
                    )
                    .on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.change_queue(cx, |it, thread, cx| {
                                it.raise_queued(thread, id, cx);
                            });
                        },
                    )),
                )
            })
            .child(
                button(
                    "edit-queued",
                    assets::IconName::Pencil,
                    "Take it back to the field and edit it",
                )
                .on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.edit_queued(id, window, cx);
                    },
                )),
            )
            .child(
                button(
                    "remove-queued",
                    assets::IconName::Trash,
                    "Remove it, it will not be sent",
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_queue(cx, |it, thread, cx| {
                        it.take_queued(thread, id, cx).detach();
                    });
                })),
            )
            .when(can_hurry, |this| {
                this.child(
                    button(
                        "send-queued",
                        assets::IconName::SendHorizontal,
                        if is_busy {
                            "Send it now, Claude reads it after the next step"
                        } else {
                            "Send it now"
                        },
                    )
                    .on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.change_queue(cx, |it, thread, cx| {
                                it.send_queued(thread, id, cx);
                            });
                        },
                    )),
                )
            })
    }

    pub(crate) fn queue(
        chat: &Chat,
        is_busy: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let queue = &chat.queue;
        let first = queue.messages.first();
        let hold = first.and_then(|it| queue.waits_for(it, &chat.moment));
        let title = hold.map_or_else(|| "Just being sent".to_string(), words);
        let messages = queue.messages.iter().enumerate();
        let rows = messages
            .map(|(ix, queued)| Self::queued_row(ix, queued, chat, is_busy, cx));
        card(cx)
            .id("queue")
            .test_support()
            .flex_shrink_0()
            .px_3()
            .py_2()
            .gap_1()
            .child(
                h_flex()
                    .gap_1()
                    .child(div().flex_1().min_w_0().child(message(title, cx)))
                    .child(
                        Button::new("clear-queue")
                            .xsmall()
                            .ghost()
                            .label("Clear all")
                            .tooltip("Remove all of them, none will be sent")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.change_queue(cx, Threads::clear_queue);
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("queue-messages")
                    .gap_1()
                    .max_h(HEIGHT)
                    .overflow_y_scroll()
                    .children(rows),
            )
    }
}

/// What a message waits for, for the user.
fn words(hold: Hold) -> String {
    match hold {
        Hold::Step => "Claude reads it after the next step".to_string(),
        Hold::Turn => "Waits for the end of this turn".to_string(),
        Hold::Background(1) => "Waits for 1 background task".to_string(),
        Hold::Background(count) => format!("Waits for {count} background tasks"),
        Hold::Failed(why) => {
            format!("{why}, so the queue waits. It goes on after your next message")
        }
        Hold::Request => "Waits for your answer to Claude".to_string(),
        Hold::Question => {
            "Claude has asked something, so the queue waits for your message"
                .to_string()
        }
        Hold::Settling => "Waits whether Claude has more to say".to_string(),
    }
}
