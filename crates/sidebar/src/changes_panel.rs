//! The changes against the last commit: the message, the commit and the list of files. The check boxes
//! are the index of git itself, so what was staged in a terminal is checked too.

use app_state::{AppState, Loadable, Slot};
use domain::{Change, ChangeKind, GitStatus, LineCounts, Operation, Staged};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    input::{InputEvent, Textarea, TextareaState},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ui::{branch_name, failed, loading, message};

/// The height of a changed file in the list.
const ROW: Pixels = px(28.);

/// How many lines of what git and the hooks have said are shown.
const SAID: usize = 200;

pub struct ChangesPanel {
    state: Entity<AppState>,
    message: Entity<TextareaState>,
    /// Waits for the end of the commit, to erase the message after a success.
    committing: Option<Task<()>>,
}

impl ChangesPanel {
    pub fn new(
        state: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder("Commit message")
        });
        cx.subscribe(&message, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            message,
            committing: None,
        }
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.message.read(cx).value().to_string();
        let done = self.state.update(cx, |state, cx| state.commit(text, cx));
        self.committing = Some(cx.spawn_in(window, async move |this, cx| {
            // The state has already written the error down and shown it, the message stays to be
            // mended.
            let is_done = done.await.is_ok();
            let updated = this.update_in(cx, |this, window, cx| {
                this.committing = None;
                if is_done {
                    this.message
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                cx.notify();
            });
            if let Err(error) = updated {
                tracing::debug!(%error, "the commit ended after its panel was closed");
            }
        }));
        cx.notify();
    }

    /// One changed file. Its height is that of all the others, the list counts with that.
    fn change(
        &self,
        ix: usize,
        change: &Change,
        is_unsaved: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let is_committing = self.state.read(cx).committing;
        let (name, folder) = match change.path.rsplit_once('/') {
            Some((folder, name)) => (name.to_string(), folder.to_string()),
            None => (change.path.clone(), String::new()),
        };
        let folder = match &change.old_path {
            Some(old) => format!("from {old}"),
            None => folder,
        };
        let (letter, color, meaning) = match change.kind {
            ChangeKind::Modified => ("M", theme.warning, "Changed"),
            ChangeKind::Added => ("A", theme.success, "New"),
            ChangeKind::Deleted => ("D", theme.danger, "Deleted"),
            ChangeKind::Renamed => ("R", theme.info, "Renamed"),
            ChangeKind::Conflicted => ("C", theme.danger, "In conflict"),
        };
        let group = SharedString::from(format!("change-{ix}"));
        let stage_tip = match change.staged {
            Staged::No => "Put the file into the next commit",
            Staged::Partly => {
                "The commit takes only a part of the changes. Put in all of them"
            }
            Staged::Yes => "Take the file out of the next commit",
        };
        let (staging, staged) = (self.state.clone(), change.clone());
        let (opening, path) = (self.state.clone(), change.path.clone());
        let (throwing, thrown) = (self.state.clone(), change.clone());
        let tip = SharedString::from(format!("{meaning}: {}", change.path));

        h_flex()
            .id(("change", ix))
            .test_support()
            .group(group.clone())
            .relative()
            .w_full()
            .h(ROW)
            .gap_2()
            .px_1()
            .text_sm()
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(|this| this.bg(theme.sidebar_accent))
            .child(
                Checkbox::new(("stage", ix))
                    .checked(change.staged == Staged::Yes)
                    .indeterminate(change.staged == Staged::Partly)
                    .disabled(is_committing)
                    .tooltip(stage_tip)
                    .on_click(move |_, _, cx| {
                        // A click would open the diff as well.
                        cx.stop_propagation();
                        let is_staged = staged.staged != Staged::Yes;
                        staging.update(cx, |state, cx| {
                            let changes = std::slice::from_ref(&staged);
                            state.set_staged(changes, is_staged, cx);
                        });
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(relative(0.6))
                    .truncate()
                    .when(change.kind == ChangeKind::Deleted, |this| {
                        this.line_through()
                    })
                    .child(match is_unsaved {
                        true => format!("{name} •"),
                        false => name,
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(folder),
            )
            .child(
                // Over the numbers, so that it takes no place from the name when it is not seen.
                div()
                    .absolute()
                    .right_6()
                    .bg(theme.sidebar_accent)
                    .invisible()
                    .group_hover(group, |this| this.visible())
                    .child(
                        Button::new(("throw-away", ix))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Undo2)
                            .disabled(is_committing)
                            .tooltip("Bring the file back to the last commit")
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let changes = vec![thrown.clone()];
                                throwing.update(cx, |state, cx| {
                                    state.ask_to_throw_away(changes, cx);
                                });
                            }),
                    ),
            )
            .children(change.lines.map(|LineCounts { added, removed }| {
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .text_xs()
                    .when(added > 0, |this| {
                        let added = format!("+{added}");
                        this.child(div().text_color(theme.success).child(added))
                    })
                    .when(removed > 0, |this| {
                        let removed = format!("−{removed}");
                        this.child(div().text_color(theme.danger).child(removed))
                    })
            }))
            .child(
                div()
                    .w_3()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(color)
                    .child(letter),
            )
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(move |_, _, cx| {
                opening.update(cx, |state, cx| state.open_diff(path.clone(), cx));
            })
            .into_any_element()
    }

    /// The number of the changes, and what can be done with all of them.
    fn header(&self, changes: &[Change], cx: &Context<Self>) -> impl IntoElement {
        let is_committing = self.state.read(cx).committing;
        let is_all = changes.iter().all(|it| it.staged == Staged::Yes);
        let is_any = changes.iter().any(Change::is_staged);
        type Act = fn(&mut AppState, &mut Context<AppState>);
        let button = |id, icon, does: &'static str, act: Act| {
            let state = self.state.clone();
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(icon)
                .tooltip(does)
                .on_click(move |_, _, cx| state.update(cx, act))
        };
        let staging = self.state.clone();
        h_flex()
            .gap_2()
            .px_1()
            .child(
                Checkbox::new("stage-all")
                    .checked(is_all)
                    .indeterminate(is_any && !is_all)
                    .disabled(is_committing)
                    .tooltip(match is_all {
                        true => "Take all files out of the next commit",
                        false => "Put all files into the next commit",
                    })
                    .on_click(move |_, _, cx| {
                        staging.update(cx, |state, cx| {
                            let changes = all_changes(state);
                            state.set_staged(&changes, !is_all, cx);
                        });
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .child(message(format!("Changes · {}", changes.len()), cx)),
            )
            .child(button(
                "all-diffs",
                IconName::FileDiff,
                "Show all changes one under the other",
                AppState::open_all_diffs,
            ))
            .child(
                button(
                    "throw-away-all",
                    IconName::Undo2,
                    "Bring all files back to the last commit",
                    |state, cx| {
                        let changes = all_changes(state);
                        state.ask_to_throw_away(changes, cx);
                    },
                )
                .disabled(is_committing),
            )
    }

    /// Why the last commit was not made, with all that git and the hooks have said.
    fn refusal(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let error = self.state.read(cx).commit_error.clone()?;
        let causes = error.causes();
        let said = causes.first().unwrap_or(&error.message).trim().to_string();
        let state = self.state.clone();
        let theme = cx.theme();
        Some(
            v_flex()
                .id("commit-error")
                .test_support()
                .flex_shrink_0()
                .gap_1()
                .p_2()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.danger)
                .child(
                    h_flex()
                        .justify_between()
                        .text_sm()
                        .child("The commit was not made")
                        .child(
                            Button::new("dismiss-commit-error")
                                .ghost()
                                .xsmall()
                                .icon(IconName::X)
                                .tooltip("Hide this")
                                .on_click(move |_, _, cx| {
                                    state.update(cx, |state, cx| {
                                        state.dismiss_commit_error(cx);
                                    });
                                }),
                        ),
                )
                .child(
                    div()
                        .id("commit-error-text")
                        .max_h(px(200.))
                        .overflow_y_scroll()
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        // The reason is at the end, and the start of a long one is in the log.
                        .child(last_lines(&said)),
                ),
        )
    }
}

fn all_changes(state: &AppState) -> Vec<Change> {
    let git = state.git.ready();
    git.map(|git| git.changes.clone()).unwrap_or_default()
}

/// The end of a text that a hook can have made of thousands of lines.
fn last_lines(text: &str) -> String {
    let lines: Vec<_> = text.lines().collect();
    match lines.len().checked_sub(SAID) {
        Some(left_out) if left_out > 0 => {
            format!(
                "… {left_out} lines before\n{}",
                lines[left_out..].join("\n")
            )
        }
        _ => text.to_string(),
    }
}

/// What has to be known before a commit: what git is in the middle of, and that it would not lead
/// from any branch.
fn note(git: &GitStatus) -> Option<&'static str> {
    Some(match git.operation {
        Some(Operation::Merge) => "A merge is under way, the commit finishes it.",
        Some(Operation::CherryPick) => {
            "A cherry-pick is under way, the commit finishes it."
        }
        Some(Operation::Revert) => "A revert is under way, the commit finishes it.",
        Some(Operation::Rebase) => {
            "A rebase is under way. After the commit go on with \
             git rebase --continue in a terminal."
        }
        None if git.is_detached => {
            "On no branch: no branch will lead to the new commit."
        }
        None => return None,
    })
}

impl Render for ChangesPanel {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = self.state.read(cx);
        let git = match &state.git {
            Loadable::Loading => return loading(cx),
            Loadable::Failed(error) => {
                let state = self.state.clone();
                return failed("retry-git", error, move |_, _, cx| {
                    state.update(cx, |state, cx| state.retry(Slot::Git, cx));
                });
            }
            Loadable::Ready(git) => git,
        };
        let staged = git.changes.iter().filter(|it| it.is_staged());
        let unsaved = staged.clone().filter(|it| state.is_unsaved(&it.path));
        let (staged, unsaved) = (staged.count(), unsaved.count());
        let has_message = !self.message.read(cx).value().trim().is_empty();
        let is_busy = state.committing;
        // A merge can end with the files as they were.
        let can_commit = staged > 0 || git.operation == Some(Operation::Merge);
        let label = match staged {
            0 => "Commit".to_string(),
            1 => "Commit 1 file".to_string(),
            staged => format!("Commit {staged} files"),
        };
        let notes = [
            note(git).map(str::to_string),
            (unsaved > 0).then(|| {
                let files = match unsaved {
                    1 => "1 file is".to_string(),
                    unsaved => format!("{unsaved} files are"),
                };
                format!("{files} not saved. The commit takes what was staged.")
            }),
        ];
        let notes = notes.into_iter().flatten().map(|note| message(note, cx));

        let count = git.changes.len();
        let changes = match git.changes.is_empty() {
            true => message("The working tree is clean.", cx).into_any_element(),
            false => uniform_list(
                "changes",
                count,
                cx.processor(|this, rows: std::ops::Range<usize>, _, cx| {
                    let state = this.state.read(cx);
                    let changes = state.git.ready().map(|git| &git.changes);
                    let changes = changes.into_iter().flatten().enumerate();
                    let changes = changes.skip(rows.start).take(rows.len());
                    changes
                        .map(|(ix, change)| {
                            let is_unsaved = state.is_unsaved(&change.path);
                            this.change(ix, change, is_unsaved, cx)
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .size_full()
            .into_any_element(),
        };
        v_flex()
            .size_full()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .text_sm()
                    .child(Icon::new(IconName::GitBranch).small())
                    .child(div().truncate().child(branch_name(git))),
            )
            .children(notes)
            .child(
                div()
                    .id("commit-message")
                    .test_support()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        Textarea::new(&self.message)
                            .appearance(false)
                            .bordered(false),
                    ),
            )
            .child(
                Button::new("commit")
                    .small()
                    .primary()
                    .w_full()
                    .label(match is_busy {
                        true => "Committing, the hooks run".to_string(),
                        false => label,
                    })
                    .loading(is_busy)
                    .disabled(!can_commit || !has_message || is_busy)
                    .tooltip("Commit what is checked, with the hooks of git")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.commit(window, cx)),
                    ),
            )
            .children(self.refusal(cx))
            .when(count > 0, |this| this.child(self.header(&git.changes, cx)))
            .child(div().flex_1().min_h_0().child(changes))
            .into_any_element()
    }
}
