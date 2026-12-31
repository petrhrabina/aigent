//! The question before files with unsaved texts are closed, threads where Claude works, programs in
//! terminals and runs of workflows end, or a worktree is removed. A dialog of the kit and not of the system, which would hold the whole window up and no
//! test could click in it.

use gpui_kit::component::{
    WindowExt,
    button::{Button, ButtonVariants},
    dialog::DialogFooter,
    v_flex,
};
use gpui_kit::{
    App, ClickEvent, Context, Entity, ParentElement, Styled, Window, component, div,
};
use thread::{Thread, ThreadStatus};
use window::{Answer, Question, WindowState};
use worktree::Loss;
use worktree::Worktree;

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
    state: Entity<WindowState>,
    window: &mut Window,
    cx: &mut App,
) -> component::dialog::DialogId {
    let title = title(question);
    let lines = lines(question);
    let has_files = !question.files.is_empty();
    let worktree = question.worktree.as_ref();
    let branch = worktree.map(|(_, loss)| loss.branch.is_some());
    window.open_alert_dialog(cx, move |alert, window, _| {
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
            "Close nothing, all goes on",
            Answer::Cancel,
        );
        let (footer, ok) = match (branch, has_files) {
            (Some(has_branch), _) => {
                let remove = button(
                    "remove-worktree",
                    "Remove",
                    "Remove the worktree with its folder",
                    Answer::Discard,
                );
                let with_branch = has_branch.then(|| {
                    button(
                        "remove-worktree-and-branch",
                        "Remove with Branch",
                        "Remove the worktree and delete its branch too",
                        Answer::DiscardWithBranch,
                    )
                });
                let footer = DialogFooter::new().child(cancel);
                let footer = footer.children(with_branch).child(remove.danger());
                (footer, Answer::Discard)
            }
            (None, true) => {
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
            (None, false) => {
                let end = button(
                    "end-threads",
                    "Stop and Close",
                    "Stop all of it and close",
                    Answer::Discard,
                );
                let footer = DialogFooter::new().child(cancel);
                (footer.child(end.primary()), Answer::Discard)
            }
        };
        let text = lines.iter().map(|it| div().child(it.clone()));
        alert
            .width(ui::DIALOG_WIDTH.to_pixels(window.rem_size()))
            .title(title.clone())
            .description(v_flex().gap_1().children(text))
            .on_ok(answer(ok))
            .on_cancel(answer(Answer::Cancel))
            .footer(footer)
    })
}

fn title(question: &Question) -> String {
    if let Some((worktree, _)) = &question.worktree {
        return format!("Remove the worktree {}?", worktree.name);
    }
    match question.files.as_slice() {
        [] => stopped(question),
        [file] => {
            let name = file.rsplit('/').next().unwrap_or(file);
            format!("Save {name} before it is closed?")
        }
        files => format!("Save {} files before they are closed?", files.len()),
    }
}

fn stopped(question: &Question) -> String {
    let of_claude = match question.threads.len() {
        0 => None,
        1 => Some("Claude".to_string()),
        count => Some(format!("Claude in {count} threads")),
    };
    let programs = match question.programs.as_slice() {
        [] => None,
        [program] => Some(program.name.clone()),
        programs => Some(format!("{} programs", programs.len())),
    };
    let runs = match question.runs.as_slice() {
        [] => None,
        [run] => Some(format!("the workflow {}", run.name)),
        runs => Some(format!("{} workflows", runs.len())),
    };
    let parts: Vec<_> = [of_claude, programs, runs].into_iter().flatten().collect();
    match parts.as_slice() {
        [] => "Close?".to_string(),
        [one] => format!("Stop {one} and close?"),
        [parts @ .., last] => {
            format!("Stop {} and {last}, and close?", parts.join(", "))
        }
    }
}

/// What happens to each of the files, the threads and the programs.
fn lines(question: &Question) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some((worktree, loss)) = &question.worktree {
        lines.extend(lines_of_worktree(worktree, loss));
    }
    match question.files.as_slice() {
        [] => {}
        files if question.worktree.is_some() => {
            let names = named(files.iter().cloned()).join(", ");
            lines.push(format!("Not saved in the editor, so it is lost: {names}"));
        }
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
    let has_files = !question.files.is_empty() && question.worktree.is_none();
    if !question.threads.is_empty() {
        lines.push(if has_files {
            // Whichever answer closes it does this too.
            "Claude ends in these threads, saved or not:".to_string()
        } else {
            "The conversations stay, but what runs in them ends:".to_string()
        });
        lines.extend(named(question.threads.iter().map(fate)));
    }
    if !question.programs.is_empty() {
        lines.push(if has_files {
            "These end in the terminals, saved or not:".to_string()
        } else {
            "What runs in a terminal ends with it:".to_string()
        });
        let programs = question.programs.iter();
        lines.extend(named(programs.map(|it| format!("• {}", it.name))));
    }
    if !question.runs.is_empty() {
        lines.push(
            "These workflows stop. What they have cost is paid, and they cannot go on later:"
                .to_string(),
        );
        let runs = question.runs.iter();
        lines.extend(named(runs.map(|it| format!("• {}", it.name))));
    }
    lines
}

/// What goes with the worktree, and what stays.
fn lines_of_worktree(worktree: &Worktree, loss: &Loss) -> Vec<String> {
    let mut lines = vec![if worktree.missing {
        "Its folder is not on the disk, only what git knows of it goes.".into()
    } else {
        format!("Its folder goes: {}", worktree.cwd.display())
    }];
    if !loss.files.is_empty() {
        let names = named(loss.files.iter().map(|it| it.path.clone()));
        lines.push(format!(
            "Changes that are in no commit, they go to the trash: {}",
            names.join(", ")
        ));
    }
    if !loss.ignored.is_empty() {
        let names = named(loss.ignored.iter().cloned());
        lines.push(format!(
            "Git ignores these and they go too: {}",
            names.join(", ")
        ));
    }
    let commits = match loss.commits.len() {
        0 => None,
        1 => Some("1 commit that is nowhere else".to_string()),
        count => Some(format!("{count} commits that are nowhere else")),
    };
    match (&loss.branch, commits) {
        (Some(branch), None) => lines.push(format!("The branch {branch} can stay.")),
        (Some(branch), Some(commits)) => lines.push(format!(
            "The branch {branch} has {commits}. Without the branch they are lost:"
        )),
        (None, None) => {}
        (None, Some(commits)) => {
            lines.push(format!("It is on no branch, so this is lost, {commits}:"));
        }
    }
    let commits = loss.commits.iter().map(|it| format!("• {it}"));
    lines.extend(named(commits));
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
    // A name made of a sentence ends with a full stop.
    format!("• {}: {lost}", thread.title.trim_end_matches('.'))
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
