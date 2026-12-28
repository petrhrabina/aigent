//! What is said above the transcript when the thread cannot be talked to as it is.

use floem::{
    IntoView, ParentView,
    reactive::SignalGet,
    views::{Decorators, Label, Stack},
};

use super::{
    context::Cx,
    parts::{ButtonKind, text_button},
};
use crate::thread::ThreadPhase;

/// What the banner shows; `None` hides it.
#[derive(Clone, PartialEq)]
struct Banner {
    text: String,
    is_error: bool,
    /// The button that opens the thread, if one is offered: its name and what it does.
    button: Option<(&'static str, &'static str)>,
}

fn banner_for(phase: ThreadPhase, is_stored: bool) -> Option<Banner> {
    let (text, is_error, button) = match phase {
        ThreadPhase::New | ThreadPhase::Open => return None,
        ThreadPhase::Stored => (
            "This thread was not loaded yet.".to_string(),
            false,
            Some((
                "Load Thread",
                "Load what was said and go on with the thread",
            )),
        ),
        ThreadPhase::Opening if is_stored => {
            ("Loading the thread…".to_string(), false, None)
        }
        ThreadPhase::Opening => ("Starting the agent…".to_string(), false, None),
        ThreadPhase::Failed { message } if is_stored => (
            format!("The thread could not be loaded: {message}"),
            true,
            Some(("Retry", "Load the thread again")),
        ),
        ThreadPhase::Failed { message } => (
            format!("The agent could not be started: {message}"),
            true,
            Some(("Retry", "Start the agent again")),
        ),
        ThreadPhase::Lost { message } => {
            (format!("{message}. Send a message to go on."), true, None)
        }
    };
    Some(Banner {
        text,
        is_error,
        button,
    })
}

pub(crate) fn banner(cx: &Cx) -> impl IntoView + use<> {
    let data = cx.data.clone();
    let active = data.active;
    let theme = cx.theme.clone();
    let build_theme = theme.clone();
    let current = move || {
        let thread = active.get();
        banner_for(thread.phase.get(), thread.id.get().is_some())
    };
    Stack::vertical()
        .children_from(current, move |banner| {
            let Some(banner) = banner else {
                return Vec::new();
            };
            let theme = build_theme.clone();
            let is_error = banner.is_error;
            let mut views = vec![
                Label::new(banner.text)
                    .style(move |s| {
                        let theme = theme();
                        s.color(if is_error {
                            theme.error
                        } else {
                            theme.dim_text
                        })
                        .text_wrap()
                        .min_width(0.0)
                    })
                    .into_any(),
            ];
            if let Some((name, does)) = banner.button {
                let data = data.clone();
                views.push(
                    text_button(
                        name,
                        does,
                        &build_theme,
                        ButtonKind::Primary,
                        || false,
                        move || data.start(),
                    )
                    .into_any(),
                );
            }
            views
        })
        .style(move |s| {
            let theme = theme();
            s.flex_col()
                .items_start()
                .width_full()
                .gap(8.0)
                .padding(10.0)
                .border_bottom(1.0)
                .border_color(theme.border)
                .apply_if(current().is_none(), |s| s.hide())
        })
}
