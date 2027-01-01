//! A form in a dialog and the confirmation of an action.

use diagnostics::Failure;
use gpui_kit::component::{
    ActiveTheme, WindowExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, AppContext, Context, Entity, Focusable, IntoElement, ParentElement, Rems,
    Render, Styled, Task, WeakFocusHandle, Window, div, rems,
};

/// One text field of a form.
pub struct Field {
    pub label: &'static str,
    pub placeholder: &'static str,
    pub value: String,
}

/// As in the kit, but it grows with the letters.
pub const DIALOG_WIDTH: Rems = rems(28.);

/// Sends the values in the same order as the fields.
type Submit<E> = Box<dyn Fn(Vec<String>, &mut App) -> Task<Result<(), E>>>;

struct Form<E> {
    fields: Vec<(&'static str, Entity<InputState>)>,
    submit_label: &'static str,
    submit: Submit<E>,
    /// Why the sending failed. The form stays open, so that it can be mended.
    error: Option<String>,
    sending: Option<Task<()>>,
}

/// Opens a form. It closes only when the sending succeeds.
///
/// As the other dialogs here it opens after the event: a menu that has asked for it has the focus until then, and
/// the keys would go back to the menu when it is not there any more.
pub fn open_form<E: Failure>(
    title: &'static str,
    submit_label: &'static str,
    fields: Vec<Field>,
    submit: impl Fn(Vec<String>, &mut App) -> Task<Result<(), E>> + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    window.defer(cx, move |window, cx| {
        show_form(title, submit_label, fields, Box::new(submit), window, cx);
    });
}

fn show_form<E: Failure>(
    title: &'static str,
    submit_label: &'static str,
    fields: Vec<Field>,
    submit: Submit<E>,
    window: &mut Window,
    cx: &mut App,
) {
    let form = cx.new(|cx| Form::new(submit_label, fields, submit, window, cx));
    let first = form
        .read(cx)
        .fields
        .first()
        .map(|(_, input)| input.focus_handle(cx));
    let needs_focus = std::cell::Cell::new(true);

    window.open_dialog(cx, move |dialog, window, cx| {
        // The dialog can be made more times, the cursor is put into the field only the first time.
        if let Some(first) = first.as_ref().filter(|_| needs_focus.replace(false)) {
            first.focus(window, cx);
        }
        dialog
            .title(title)
            .w(rems(26.25).to_pixels(window.rem_size()))
            .child(form.clone())
    });
}

impl<E: Failure> Form<E> {
    fn new(
        submit_label: &'static str,
        fields: Vec<Field>,
        submit: Submit<E>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fields = fields
            .into_iter()
            .map(|field| {
                let input = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(field.placeholder)
                        .default_value(field.value)
                });
                cx.subscribe_in(
                    &input,
                    window,
                    |this, _, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.send(window, cx);
                        }
                    },
                )
                .detach();
                (field.label, input)
            })
            .collect();
        Self {
            fields,
            submit_label,
            submit,
            error: None,
            sending: None,
        }
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sending.is_some() {
            return;
        }
        let values = self
            .fields
            .iter()
            .map(|(_, input)| input.read(cx).value().to_string())
            .collect();
        let result = (self.submit)(values, cx);
        self.error = None;
        self.sending = Some(cx.spawn_in(window, async move |this, cx| {
            let error = result.await.err();
            let is_sent = error.is_none();
            let shown = this.update_in(cx, |this, window, cx| {
                this.sending = None;
                this.error = error.map(|error| error.to_string());
                cx.notify();
                if is_sent {
                    window.close_dialog(cx);
                }
            });
            if let Err(error) = shown {
                tracing::debug!(%error, "the form was sent after its window was closed");
            }
        }));
        cx.notify();
    }
}

impl<E: Failure> Render for Form<E> {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_sending = self.sending.is_some();

        v_flex()
            .gap_3()
            .children(self.fields.iter().map(|(label, input)| {
                v_flex()
                    .gap_1()
                    .child(div().text_sm().child(*label))
                    .child(Input::new(input).disabled(is_sending))
            }))
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    div().text_sm().text_color(cx.theme().danger).child(error),
                )
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-form")
                            .label("Cancel")
                            .tooltip("Close the form, nothing is changed")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("submit-form")
                            .primary()
                            .label(self.submit_label)
                            .tooltip("Send what is filled in")
                            .loading(is_sending)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.send(window, cx);
                            })),
                    ),
            )
    }
}

/// What gives the focus back to where it is now, for a dialog that is just being opened. The kit would do
/// it only once the dialog has faded, and a window without a focus takes it meanwhile.
fn focus_keeper(
    window: &Window,
    cx: &App,
) -> impl Fn(&mut Window, &mut App) + Clone + 'static {
    let focused = window.focused(cx).map(|it| it.downgrade());
    move |window, cx| {
        let focused = focused.as_ref().and_then(WeakFocusHandle::upgrade);
        if let Some(focused) = focused.filter(|it| it.is_rendered(window)) {
            focused.focus(window, cx);
        }
    }
}

/// Asks before an action that is hard to take back. The focus goes back to where it was.
pub fn confirm(
    title: &'static str,
    description: String,
    ok: &'static str,
    action: impl Fn(&mut App) + Clone + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    window.defer(cx, move |window, cx| {
        let go_back = focus_keeper(window, cx);
        window.open_alert_dialog(cx, move |alert, window, _| {
            let action = action.clone();
            let (confirmed, cancelled) = (go_back.clone(), go_back.clone());
            alert
                .width(DIALOG_WIDTH.to_pixels(window.rem_size()))
                .confirm()
                .title(title)
                .description(description.clone())
                .ok_text(ok)
                .on_ok(move |_, window, cx| {
                    // Before the action, which can open something else.
                    confirmed(window, cx);
                    action(cx);
                    true
                })
                .on_cancel(move |_, window, cx| {
                    cancelled(window, cx);
                    true
                })
        });
    });
}

/// Says something that the user only reads. The focus goes back to where it was.
pub fn tell(
    title: &'static str,
    description: String,
    window: &mut Window,
    cx: &mut App,
) {
    window.defer(cx, move |window, cx| {
        let go_back = focus_keeper(window, cx);
        window.open_alert_dialog(cx, move |alert, window, _| {
            let go_back = go_back.clone();
            alert
                .width(DIALOG_WIDTH.to_pixels(window.rem_size()))
                .title(title)
                .description(description.clone())
                .on_close(move |_, window, cx| go_back(window, cx))
        });
    });
}
