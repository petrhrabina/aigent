//! The changes against the last commit: the message, the commit and the list of files. The check boxes
//! are the index of git itself, so what was staged in a terminal is checked too.
//!
//! The panel knows nothing of the window. It works with [`Changes`], who makes it gives it the rest by
//! [`ChangesPanel::set_unsaved`], and [`Event`] says what the user has done in it.

use std::collections::HashSet;

use git::{Change, ChangeKind, Changes, Operation, Staged, Status};
use gpui_kit::assets::IconName;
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
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, EventEmitter, InteractiveElement,
    IntoElement, ParentElement, Pixels, Render, SharedString,
    StatefulInteractiveElement, Styled, Task, TestSupportExt, Window, div, px,
    relative, uniform_list,
};
use loadable::{Loadable, causes};
use ui::{failed, line_counts, loading, message};

/// The height of a changed file in the list.
const ROW: Pixels = px(28.);

/// How many lines of what git and the hooks have said are shown.
const SAID: usize = 200;

/// What the user has done in the panel, when it is for somebody else.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// On a changed file, by its path in the folder.
    FileClicked(String),
    /// On the button of all changes.
    AllFilesClicked,
    /// On the button that brings these back to the last commit. Nobody has asked the user yet.
    ThrowAwayClicked(Vec<Change>),
}

pub struct ChangesPanel {
    changes: Entity<Changes>,
    /// The paths of the files that are open with a text that is not saved.
    unsaved: HashSet<String>,
    message: Entity<TextareaState>,
    /// Waits for the end of the commit, to erase the message after a success.
    committing: Option<Task<()>>,
}

impl EventEmitter<Event> for ChangesPanel {}

impl ChangesPanel {
    pub fn new(
        changes: Entity<Changes>,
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
        cx.observe(&changes, |_, _, cx| cx.notify()).detach();
        Self {
            changes,
            unsaved: HashSet::new(),
            message,
            committing: None,
        }
    }

    /// Which files of the folder are open with a text that is not saved. The commit does not take it.
    pub fn set_unsaved(&mut self, unsaved: HashSet<String>, cx: &mut Context<Self>) {
        if self.unsaved != unsaved {
            self.unsaved = unsaved;
            cx.notify();
        }
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.message.read(cx).value().to_string();
        let done = self.changes.update(cx, |it, cx| it.commit(text, cx));
        self.committing = Some(cx.spawn_in(window, async move |this, cx| {
            // The error is already written down and shown, the message stays to be mended.
            let is_done = done.await;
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

    /// Whether the file goes into the next commit.
    fn stage_box(&self, ix: usize, change: &Change, cx: &Context<Self>) -> Checkbox {
        let is_committing = self.changes.read(cx).is_committing();
        let stage_tip = match change.staged {
            Staged::No => "Put the file into the next commit",
            Staged::Partly => {
                "The commit takes only a part of the changes. Put in all of them"
            }
            Staged::Yes => "Take the file out of the next commit",
        };
        let (staging, staged) = (self.changes.clone(), change.clone());
        Checkbox::new(("stage", ix))
            .checked(change.staged == Staged::Yes)
            .indeterminate(change.staged == Staged::Partly)
            .disabled(is_committing)
            .tooltip(stage_tip)
            .on_click(move |_, _, cx| {
                // A click would open the diff as well.
                cx.stop_propagation();
                let is_staged = staged.staged != Staged::Yes;
                staging.update(cx, |it, cx| {
                    it.set_staged(std::slice::from_ref(&staged), is_staged, cx);
                });
            })
    }

    fn throw_away_button(
        &self,
        ix: usize,
        change: &Change,
        cx: &Context<Self>,
    ) -> Button {
        let is_committing = self.changes.read(cx).is_committing();
        let thrown = change.clone();
        Button::new(("throw-away", ix))
            .ghost()
            .xsmall()
            .icon(IconName::Undo2)
            .disabled(is_committing)
            .tooltip("Bring the file back to the last commit")
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(Event::ThrowAwayClicked(vec![thrown.clone()]));
            }))
    }

    fn commit_button(
        label: String,
        is_busy: bool,
        can_commit: bool,
        cx: &Context<Self>,
    ) -> Button {
        Button::new("commit")
            .small()
            .primary()
            .w_full()
            .label(if is_busy {
                "Committing, the hooks run".to_string()
            } else {
                label
            })
            .loading(is_busy)
            .disabled(!can_commit || is_busy)
            .tooltip("Commit what is checked, with the hooks of git")
            .on_click(cx.listener(|this, _, window, cx| this.commit(window, cx)))
    }

    /// One changed file. Its height is that of all the others, the list counts with that.
    fn change(&self, ix: usize, change: &Change, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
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
        let path = change.path.clone();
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
            .child(self.stage_box(ix, change, cx))
            .child(ui::file_icon(&change.path, cx).size_4())
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(relative(0.6))
                    .truncate()
                    .when(change.kind == ChangeKind::Deleted, |this| {
                        this.line_through()
                    })
                    .child(if self.unsaved.contains(&change.path) {
                        format!("{name} •")
                    } else {
                        name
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
                    .group_hover(group, Styled::visible)
                    .child(self.throw_away_button(ix, change, cx)),
            )
            .children(
                change
                    .lines
                    .map(|lines| line_counts(lines.added, lines.removed, cx)),
            )
            .child(
                div()
                    .w_3()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(color)
                    .child(letter),
            )
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(Event::FileClicked(path.clone()));
            }))
            .into_any_element()
    }

    /// The number of the changes, and what can be done with all of them.
    fn header(&self, changes: &[Change], cx: &Context<Self>) -> impl IntoElement {
        let is_committing = self.changes.read(cx).is_committing();
        let is_all = changes.iter().all(|it| it.staged == Staged::Yes);
        let is_any = changes.iter().any(Change::is_staged);
        let button =
            |id, icon, does: &'static str, clicked: fn(&Changes) -> Event| {
                Button::new(id)
                    .ghost()
                    .xsmall()
                    .icon(icon)
                    .tooltip(does)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let clicked = clicked(this.changes.read(cx));
                        cx.emit(clicked);
                    }))
            };
        let staging = self.changes.clone();
        h_flex()
            .gap_2()
            .px_1()
            .child(
                Checkbox::new("stage-all")
                    .checked(is_all)
                    .indeterminate(is_any && !is_all)
                    .disabled(is_committing)
                    .tooltip(if is_all {
                        "Take all files out of the next commit"
                    } else {
                        "Put all files into the next commit"
                    })
                    .on_click(move |_, _, cx| {
                        staging.update(cx, |it, cx| {
                            let all = it.changed().to_vec();
                            it.set_staged(&all, !is_all, cx);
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
                |_| Event::AllFilesClicked,
            ))
            .child(
                button(
                    "throw-away-all",
                    IconName::Undo2,
                    "Bring all files back to the last commit",
                    |changes| Event::ThrowAwayClicked(changes.changed().to_vec()),
                )
                .disabled(is_committing),
            )
    }

    /// Why the last commit was not made, with all that git and the hooks have said.
    fn refusal(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let error = self.changes.read(cx).commit_error()?;
        let reason = error.to_string();
        let causes = causes(error);
        let said = causes.first().unwrap_or(&reason).trim().to_string();
        let changes = self.changes.clone();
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
                                    changes.update(cx, |changes, cx| {
                                        changes.dismiss_commit_error(cx);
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
fn note(git: &Status) -> Option<&'static str> {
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
        let changes = self.changes.read(cx);
        let git = match changes.status() {
            Loadable::Loading => return loading(cx),
            Loadable::Failed(error) => {
                let changes = self.changes.clone();
                return failed("retry-git", error, move |_, _, cx| {
                    changes.update(cx, Changes::retry);
                });
            }
            Loadable::Ready(git) => git,
        };
        let staged = git.changes.iter().filter(|it| it.is_staged());
        let unsaved = staged.clone().filter(|it| self.unsaved.contains(&it.path));
        let (staged, unsaved) = (staged.count(), unsaved.count());
        let has_message = !self.message.read(cx).value().trim().is_empty();
        let is_busy = changes.is_committing();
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
        let changes = if git.changes.is_empty() {
            message("The working tree is clean.", cx).into_any_element()
        } else {
            uniform_list(
                "changes",
                count,
                cx.processor(|this, rows: std::ops::Range<usize>, _, cx| {
                    let changes = this.changes.read(cx).changed().iter().enumerate();
                    let changes = changes.skip(rows.start).take(rows.len());
                    changes
                        .map(|(ix, change)| this.change(ix, change, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .size_full()
            .into_any_element()
        };
        v_flex()
            .size_full()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .text_sm()
                    .child(Icon::new(IconName::GitBranch).small())
                    .child(div().truncate().child(git.branch_name().to_string())),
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
            .child(Self::commit_button(
                label,
                is_busy,
                can_commit && has_message,
                cx,
            ))
            .children(self.refusal(cx))
            .when(count > 0, |this| this.child(self.header(&git.changes, cx)))
            .child(div().flex_1().min_h_0().child(changes))
            .into_any_element()
    }
}
