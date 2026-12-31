//! The notifications of macOS: when a terminal has something for the user who is elsewhere, and what a
//! click on one does. GPUI sends them, only from the installed application: macOS takes none from a bare
//! program, as `task run` starts it.

use std::time::Duration;

use gpui_kit::{App, Context, SystemNotification, Window};
use terminal::{Event, Id};
use window::WindowState;

use super::Workbench;

/// What a notification leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum About {
    Terminal(Id),
}

impl About {
    /// The name that macOS gives back with a click, and by which a new one takes the place of the last
    /// one about the same. A notification outlives the application and the ids do not, so it has the
    /// number of the process.
    fn tag(self) -> String {
        let Self::Terminal(id) = self;
        format!("{}-terminal-{id}", std::process::id())
    }
}

/// Tells the user something wherever they are. It is the only place that does so.
fn send(about: About, title: &str, body: &str, cx: &App) {
    cx.show_system_notification(SystemNotification {
        tag: about.tag().into(),
        title: plain(title).into(),
        body: plain(body).into(),
        actions: Vec::new(),
    });
}

/// Without what is not seen: a program could turn the direction of the text by it and so write another
/// one than it has sent.
fn plain(text: &str) -> String {
    let is_hidden = |it: char| {
        it.is_control()
            || matches!(it,
                '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{feff}'
                | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}')
    };
    let shown = text.chars().filter(|it| *it == '\n' || !is_hidden(*it));
    shown.collect()
}

/// How a command has ended.
fn ended(code: Option<i32>, took: Duration) -> String {
    let took = ui::seconds(took);
    match code {
        Some(0) => format!("Done in {took}"),
        Some(code) => format!("Failed in {took}, exit code {code}"),
        None => format!("Ended after {took}"),
    }
}

impl Workbench {
    /// Hears of the terminals, and of the clicks on the notifications.
    pub(crate) fn follow_notices(
        state: &gpui_kit::Entity<WindowState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(terminals) = state.read(cx).terminals().cloned() {
            cx.subscribe_in(&terminals, window, |this, _, event, window, cx| {
                this.tell_of_terminal(event, window, cx);
            })
            .detach();
        }
        let (this, window) = (cx.weak_entity(), window.window_handle());
        cx.on_system_notification_response(move |response, cx| {
            cx.activate(true);
            let gone = window.update(cx, |_, window, cx| {
                window.activate_window();
                this.update(cx, |this, cx| {
                    this.notice_clicked(&response.tag, window, cx);
                })
            });
            if !matches!(gone, Ok(Ok(()))) {
                tracing::debug!(
                    "a notification was clicked after the window was closed"
                );
            }
        });
    }

    fn tell_of_terminal(&self, event: &Event, window: &Window, cx: &App) {
        let (id, text) = match event {
            Event::CommandEnded {
                terminal,
                code,
                took,
            } => {
                let after = self
                    .state
                    .read(cx)
                    .settings(cx)
                    .terminal
                    .notify_after_seconds;
                if after == 0 || *took < Duration::from_secs(after) {
                    return;
                }
                (*terminal, ended(*code, *took))
            }
            Event::NotificationAsked {
                terminal,
                title,
                body,
            } => {
                let texts = [title.as_str(), body.as_str()];
                let texts = texts.into_iter().filter(|it| !it.trim().is_empty());
                (*terminal, texts.collect::<Vec<_>>().join("\n"))
            }
            _ => return,
        };
        let is_there = super::is_bottom_seen(self.state.read(cx))
            && self.terminals.read(cx).is_user_in(id, window, cx);
        if is_there || text.is_empty() {
            return;
        }
        if let Some(name) = self.name_of(id, cx) {
            send(About::Terminal(id), &name, &text, cx);
        }
    }

    /// The task, or the folder of the shell. Not the title: many a shell writes the command into it.
    fn name_of(&self, id: Id, cx: &App) -> Option<String> {
        let terminals = self.state.read(cx).terminals()?.read(cx);
        let terminal = terminals.find(id)?.terminal.read(cx);
        if let Some(task) = terminal.task() {
            return Some(format!("task {task}"));
        }
        let folder = terminal.folder();
        let name = folder.file_name().unwrap_or(folder.as_os_str());
        Some(name.to_string_lossy().into_owned())
    }

    fn notice_clicked(
        &self,
        tag: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One of an earlier run is about nothing that is here.
        let terminals = self.state.read(cx).terminals();
        let clicked = terminals.and_then(|it| {
            let mut ids = it.read(cx).all().iter().map(|it| it.id);
            ids.find(|id| About::Terminal(*id).tag() == tag)
        });
        let Some(id) = clicked else {
            return;
        };
        let is_shown = self
            .state
            .update(cx, |state, cx| state.go_to_terminal(id, cx));
        if is_shown {
            self.terminals.update(cx, |it, cx| it.focus(window, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_program_has_hidden_in_its_text_is_left_out() {
        assert_eq!(plain("a\u{202e}b\x1b[1m\r\nč 😀"), "ab[1m\nč 😀");
    }
}
