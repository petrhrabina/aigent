//! The question before files with unsaved texts are closed or threads where Claude works end. A dialog of
//! the kit and not of the system, which would hold the whole window up and no test could click in it.

use app_state::{Answer, AppState, Question};
use domain::{Thread, ThreadStatus};
use gpui_kit::component::{
    WindowExt,
    button::{Button, ButtonVariants},
    dialog::DialogFooter,
    v_flex,
};
use gpui_kit::*;

use crate::Workbench;

/// The names of more files or threads would not fit.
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
    let title = title(question);
    let lines = lines(question);
    let has_files = !question.files.is_empty();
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
        let cancel = button(
            "cancel-close",
            "Cancel",
            "Close nothing, Claude works on",
            Answer::Cancel,
        );
        let (footer, ok) = match has_files {
            true => {
                let discard = button(
                    "discard-files",
                    "Don't Save",
                    "Close without saving, the changes are lost",
                    Answer::Discard,
                );
                let save = button(
                    "save-files",
                    "Save",
                    "Save and then close",
                    Answer::Save,
                );
                let footer = DialogFooter::new().child(discard).child(cancel);
                (footer.child(save.primary()), Answer::Save)
            }
            false => {
                let end = button(
                    "end-threads",
                    "Stop and Close",
                    "Stop Claude and close",
                    Answer::Discard,
                );
                let footer = DialogFooter::new().child(cancel);
                (footer.child(end.primary()), Answer::Discard)
            }
        };
        let text = lines.iter().map(|it| div().child(it.clone()));
        alert
            .title(title.clone())
            .description(v_flex().gap_1().children(text))
            .on_ok(answer(ok))
            .on_cancel(answer(Answer::Cancel))
            .footer(footer)
    })
}

fn title(question: &Question) -> String {
    match (question.files.as_slice(), question.threads.len()) {
        ([], 1) => "Stop Claude and close?".to_string(),
        ([], count) => format!("Stop Claude in {count} threads and close?"),
        ([file], _) => {
            let name = file.rsplit('/').next().unwrap_or(file);
            format!("Save {name} before it is closed?")
        }
        (files, _) => {
            format!("Save {} files before they are closed?", files.len())
        }
    }
}

/// What happens to each of the files and the threads.
fn lines(question: &Question) -> Vec<String> {
    let mut lines = Vec::new();
    match question.files.as_slice() {
        [] => {}
        [_] => lines.push(
            "The disk does not have its text. Without a save it is lost."
                .to_string(),
        ),
        files => {
            let names = named(files.iter().cloned());
            lines.push(format!(
                "The disk does not have their texts. Without a save they are lost: {}",
                names.join(", ")
            ));
        }
    }
    if question.threads.is_empty() {
        return lines;
    }
    lines.push(match question.files.is_empty() {
        true => "The conversations stay, but what runs in them ends:".to_string(),
        // Whichever answer closes it does this too.
        false => "Claude ends in these threads, saved or not:".to_string(),
    });
    lines.extend(named(question.threads.iter().map(fate)));
    lines
}

/// The name of the thread and what it loses.
fn fate(thread: &Thread) -> String {
    let lost = match thread.status {
        ThreadStatus::Working => "the answer that is being written stops here",
        ThreadStatus::Waiting => "what Claude asks about is not done",
        // Nothing else keeps it here.
        ThreadStatus::Idle | ThreadStatus::Failed => {
            "what runs in the background ends"
        }
    };
    format!("• {}: {lost}", thread.title)
}

fn named(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut names: Vec<_> = names.collect();
    let rest = names.len().saturating_sub(NAMED);
    if rest > 0 {
        names.truncate(NAMED);
        names.push(format!("and {rest} more"));
    }
    names
}
