//! The question before files with unsaved texts are closed. A dialog of the kit and not of the system,
//! which would hold the whole window up and no test could click in it.

use app_state::{Answer, AppState, Question};
use gpui_kit::component::{
    WindowExt,
    button::{Button, ButtonVariants},
    dialog::DialogFooter,
};
use gpui_kit::*;

use crate::Workbench;

/// The names of more files would not fit.
const NAMED: usize = 8;

impl Workbench {
    /// Shows the question that waits for its answer, and hides one that has got it.
    pub(crate) fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.state.read(cx).question.clone();
        let shown = self.question.as_ref().map(|(question, _)| question);
        if shown == wanted.as_ref() {
            return;
        }
        if let Some((_, dialog)) = self.question.take() {
            window.close_dialog_by_id(dialog, cx);
        }
        if let Some(question) = wanted {
            let dialog = open(&question, self.state.clone(), window, cx);
            self.question = Some((question, dialog));
        }
    }
}

fn open(
    question: &Question,
    state: Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> component::dialog::DialogId {
    let (title, text) = words(&question.files);
    window.open_alert_dialog(cx, move |alert, _, _| {
        // The dialog closes once the state has the answer.
        let answer = |answer: Answer| {
            let state = state.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                state.update(cx, |state, cx| state.answer(answer, cx));
                false
            }
        };
        let button = |id, label, does, given: Answer| {
            let answer = answer(given);
            Button::new(id).label(label).tooltip(does).on_click(
                move |event, window, cx| {
                    answer(event, window, cx);
                },
            )
        };
        alert
            .title(title.clone())
            .description(text.clone())
            .on_ok(answer(Answer::Save))
            .on_cancel(answer(Answer::Cancel))
            .footer(
                DialogFooter::new()
                    .child(button(
                        "discard-files",
                        "Don't Save",
                        "Close without saving, the changes are lost",
                        Answer::Discard,
                    ))
                    .child(button(
                        "cancel-close",
                        "Cancel",
                        "Close nothing",
                        Answer::Cancel,
                    ))
                    .child(
                        button(
                            "save-files",
                            "Save",
                            "Save and then close",
                            Answer::Save,
                        )
                        .primary(),
                    ),
            )
    })
}

/// The title and the text of the dialog.
fn words(files: &[String]) -> (String, String) {
    if let [file] = files {
        let name = file.rsplit('/').next().unwrap_or(file);
        return (
            format!("Save {name} before it is closed?"),
            "The disk does not have its text. Without a save it is lost."
                .to_string(),
        );
    }
    let mut names = files.iter().take(NAMED).cloned().collect::<Vec<_>>();
    if files.len() > NAMED {
        names.push(format!("and {} more", files.len() - NAMED));
    }
    (
        format!("Save {} files before they are closed?", files.len()),
        format!(
            "The disk does not have their texts. Without a save they are lost: {}",
            names.join(", ")
        ),
    )
}
