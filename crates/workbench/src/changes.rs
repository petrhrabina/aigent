//! The commands over the changes in git, and the question before some are thrown away.

use app_state::{AppState, EditorTab, TabKind, ThrowAway};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    WindowExt,
    button::{Button, ButtonVariants},
    dialog::{DialogFooter, DialogId},
};
use gpui_kit::*;

use crate::Workbench;

actions!(
    aigent,
    [
        /// To the next change against the last commit, in the editor and in a diff.
        NextChange,
        PreviousChange,
        /// The diff of the file in the selected tab.
        ShowFileChanges,
        ShowAllChanges,
    ]
);

type Command = (&'static str, IconName, Box<dyn Action>);

/// Those of the palette, by their names there.
pub(crate) fn commands() -> [Command; 4] {
    [
        ("Next Change", IconName::ArrowDown, Box::new(NextChange)),
        (
            "Previous Change",
            IconName::ArrowUp,
            Box::new(PreviousChange),
        ),
        (
            "Show Changes of File",
            IconName::FileDiff,
            Box::new(ShowFileChanges),
        ),
        (
            "Show All Changes",
            IconName::FileDiff,
            Box::new(ShowAllChanges),
        ),
    ]
}

/// Whether the action has something to do now, `None` when it is not one of these.
pub(crate) fn is_offered(action: &dyn Action, state: &AppState) -> Option<bool> {
    let is = |other: &dyn Action| action.partial_eq(other);
    let has_changes = state.active_file().is_some_and(|it| it.state.has_changes);
    if is(&NextChange) || is(&PreviousChange) {
        let tab = state.active_tab();
        let is_diff = tab.is_some_and(|tab| tab.kind.is_diff());
        return Some(is_diff || has_changes);
    }
    if is(&ShowFileChanges) {
        return Some(has_changes);
    }
    is(&ShowAllChanges).then(|| {
        let git = state.git.ready();
        state.offers(domain::Feature::Changes)
            && git.is_some_and(|git| !git.changes.is_empty())
    })
}

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("alt-f5", NextChange, None),
        KeyBinding::new("alt-shift-f5", PreviousChange, None),
        KeyBinding::new("f7", NextChange, None),
        KeyBinding::new("shift-f7", PreviousChange, None),
    ]);
}

impl Workbench {
    pub(crate) fn with_change_actions(&self, root: Div, cx: &Context<Self>) -> Div {
        let root = self.on::<NextChange>(
            root,
            |this, window, cx| this.go_to_change(true, window, cx),
            cx,
        );
        let root = self.on::<PreviousChange>(
            root,
            |this, window, cx| this.go_to_change(false, window, cx),
            cx,
        );
        let root = self.on::<ShowFileChanges>(
            root,
            |this, _, cx| {
                this.state
                    .update(cx, |state, cx| state.open_diff_of_file(cx));
            },
            cx,
        );
        self.on::<ShowAllChanges>(
            root,
            |this, _, cx| {
                this.state.update(cx, |state, cx| state.open_all_diffs(cx));
            },
            cx,
        )
    }

    pub(crate) fn go_to_change(
        &mut self,
        is_next: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kind = self.state.read(cx).active_tab().map(|tab| tab.kind);
        match kind {
            Some(TabKind::Diff | TabKind::Edit(_)) => self
                .diff
                .update(cx, |diff, cx| diff.go_to_change(is_next, cx)),
            Some(TabKind::File) => self.file.update(cx, |file, cx| {
                file.go_to_change(is_next, window, cx);
            }),
            Some(TabKind::Workflow(_)) | None => {}
        }
    }

    /// Shows the question that waits for its answer, and hides one that has got it.
    pub(crate) fn ask_to_throw_away(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wanted = self.state.read(cx).throw_away.clone();
        let shown = self.throwing_away.as_ref().map(|(question, _)| question);
        if shown == wanted.as_ref() {
            return;
        }
        if let Some((_, dialog)) = self.throwing_away.take() {
            window.close_dialog_by_id(dialog, cx);
        }
        if let Some(question) = wanted {
            let dialog = open(&question, self.state.clone(), window, cx);
            self.throwing_away = Some((question, dialog));
        }
    }
}

/// What the path bar of a tab calls it.
pub(crate) fn path_of(tab: &EditorTab) -> &str {
    match tab.path.as_str() {
        EditorTab::ALL => tab.name(),
        path => path,
    }
}

/// The names of more files would not fit.
const NAMED: usize = 12;

fn open(
    question: &ThrowAway,
    state: Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> DialogId {
    let (title, lines) = words(question);
    window.open_alert_dialog(cx, move |alert, _, _| {
        // The dialog closes once the state has the answer.
        let answer = |is_confirmed: bool| {
            let state = state.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                state.update(cx, |state, cx| {
                    state.answer_throw_away(is_confirmed, cx);
                });
                false
            }
        };
        let button = |id, label, does, is_confirmed| {
            let answer = answer(is_confirmed);
            Button::new(id).label(label).tooltip(does).on_click(
                move |event, window, cx| {
                    answer(event, window, cx);
                },
            )
        };
        let lines = lines.iter().map(|line| div().child(line.clone()));
        alert
            .title(title.clone())
            .description(div().children(lines))
            // The key Enter does not lose anything.
            .on_ok(answer(false))
            .on_cancel(answer(false))
            .footer(
                DialogFooter::new()
                    .child(button(
                        "keep-changes",
                        "Cancel",
                        "Leave the files as they are",
                        false,
                    ))
                    .child(
                        button(
                            "throw-away-changes",
                            "Throw Away",
                            "Bring the files back to the last commit",
                            true,
                        )
                        .danger(),
                    ),
            )
    })
}

/// The title and the lines of the dialog.
fn words(question: &ThrowAway) -> (String, Vec<String>) {
    let changes = &question.changes;
    let title = match changes.as_slice() {
        [change] => {
            let name = change.path.rsplit('/').next().unwrap_or(&change.path);
            format!("Throw away the changes in {name}?")
        }
        changes => format!("Throw away the changes in {} files?", changes.len()),
    };
    let mut lines = vec![
        "It goes back to the last commit, staged changes too. What it is now goes to the \
         Trash."
            .to_string(),
    ];
    if changes.len() > 1 {
        lines[0] =
            "They go back to the last commit, staged changes too. What they are \
                    now goes to the Trash."
                .to_string();
        let named = changes.iter().take(NAMED);
        lines.extend(named.map(|change| change.path.clone()));
        if changes.len() > NAMED {
            lines.push(format!("and {} more", changes.len() - NAMED));
        }
    }
    if !question.unsaved.is_empty() {
        let files = question.unsaved.join(", ");
        lines.push(format!("The text that is not saved stays open: {files}"));
    }
    (title, lines)
}
