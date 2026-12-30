//! The messages that wait until Claude finishes, above the field they were written in.

use domain::Queue;
use gpui_kit::component::{
    Icon, Sizable,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Context, InteractiveElement, IntoElement, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, TestSupportExt, assets, div, px,
};
use ui::message;

use crate::ThreadView;
use crate::composer::card;

/// How high the messages can be, more of them scroll.
const HEIGHT: Pixels = px(140.);

impl ThreadView {
    pub(crate) fn queue(
        &self,
        queue: &Queue,
        is_busy: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let title = match &queue.held {
            Some(why) => {
                format!(
                    "{why}, so the queue waits. It goes on after your next message"
                )
            }
            None => "Queued, sent after this answer".to_string(),
        };
        let messages = queue.messages.iter().enumerate();
        let rows = messages.map(|(ix, queued)| {
            let id = queued.id;
            let first = queued.text.lines().next().unwrap_or_default();
            let button = |name, icon, does: &'static str| {
                Button::new((name, ix))
                    .xsmall()
                    .ghost()
                    .icon(Icon::new(icon))
                    .tooltip(does)
            };
            h_flex()
                .gap_1()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .child(first.to_string()),
                )
                .when(ix > 0, |this| {
                    this.child(
                        button(
                            "raise-queued",
                            assets::IconName::ArrowUp,
                            "Send it before the one above",
                        )
                        .on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.change_queue(cx, |state, thread, cx| {
                                    state.raise_queued(thread, id, cx);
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
                    .on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.change_queue(cx, |state, thread, cx| {
                                state.take_queued(thread, id, cx).detach();
                            });
                        },
                    )),
                )
                .child(
                    button(
                        "send-queued",
                        assets::IconName::SendHorizontal,
                        if is_busy {
                            "Send it now, which stops this answer"
                        } else {
                            "Send it now"
                        },
                    )
                    .on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.change_queue(cx, |state, thread, cx| {
                                state.send_queued(thread, id, cx);
                            });
                        },
                    )),
                )
        });
        card(cx)
            .id("queue")
            .test_support()
            .px_3()
            .py_2()
            .gap_1()
            .child(message(title, cx))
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
