//! The window in place of the usual one when Aigent cannot start, such as when a newer version has
//! changed the database.

use std::path::Path;

use domain::BackendError;
use gpui_kit::component::{
    ActiveTheme,
    alert::Alert,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, TaskExt,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, open_window, px,
    size,
};

struct Failure {
    text: SharedString,
}

/// Tells what failed and why, and where the log is, if there is any.
pub(crate) fn show(error: &BackendError, log: Option<&Path>, cx: &mut App) {
    let failure = Failure {
        text: text(error, log).into(),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(
            None,
            size(px(620.), px(280.)),
            cx,
        )),
        titlebar: Some(TitlebarOptions {
            title: Some("Aigent cannot start".into()),
            ..TitlebarOptions::default()
        }),
        ..WindowOptions::default()
    };
    open_window(options, cx, |_, cx| cx.new(|_| failure)).detach_and_log_err(cx);
    // Without a window that is behind the others it would seem that nothing has happened.
    cx.activate(true);
}

/// The error, its causes and the way to the log, each on a line of its own. All of it is the text of
/// the alert, a long title would be cut.
fn text(error: &BackendError, log: Option<&Path>) -> String {
    let mut lines = vec![error.message.clone()];
    lines.extend(error.causes());
    lines.extend(log.map(|log| format!("Log: {}", log.display())));
    lines.join("\n")
}

impl Render for Failure {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .size_full()
            .gap_4()
            .p_4()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .id("start-failure")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        Alert::error("start-error", self.text.clone())
                            .title("Aigent cannot start"),
                    ),
            )
            .child(
                h_flex().justify_end().child(
                    Button::new("quit")
                        .primary()
                        .label("Quit")
                        .tooltip("Close Aigent")
                        .on_click(|_, _, cx| cx.quit()),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::Path;

    use domain::BackendError;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, TestAppContext};

    /// The words of the window are those of the error, down to its last cause.
    #[gpui_kit::test]
    fn a_failed_start_says_why_in_a_window(cx: &mut TestAppContext) {
        let cause = BackendError::failed("a cause", io::Error::other("no disk"));
        let error = BackendError::failed("The database is broken", cause);
        let text = super::text(&error, Some(Path::new("/logs/run.jsonl")));
        assert_eq!(
            text,
            "The database is broken\na cause\nno disk\nLog: /logs/run.jsonl"
        );

        cx.update(|cx| {
            gpui_kit::init(cx);
            super::show(&error, None, cx);
        });
        cx.run_until_parked();
        let window = cx.windows()[0];
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.find("quit").visible());
        })
        .unwrap();
    }
}
