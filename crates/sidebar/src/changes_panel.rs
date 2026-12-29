//! The changes against the last commit: the message, the commit and the list of files.

use app_state::{AppState, Loadable, Slot};
use domain::{Change, ChangeKind, LineCounts};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    input::{InputEvent, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ui::{branch_name, failed, loading, message};

pub struct ChangesPanel {
    state: Entity<AppState>,
    message: Entity<TextareaState>,
    /// The commit that runs, when it succeeds the message is erased.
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

    fn change(
        &self,
        ix: usize,
        change: &Change,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (name, folder) = match change.path.rsplit_once('/') {
            Some((folder, name)) => (name.to_string(), folder.to_string()),
            None => (change.path.clone(), String::new()),
        };
        let (letter, color) = match change.kind {
            ChangeKind::Modified => ("M", theme.warning),
            ChangeKind::Added => ("A", theme.success),
            ChangeKind::Deleted => ("D", theme.danger),
        };
        let (staged_state, staged_path) = (self.state.clone(), change.path.clone());
        let (open_state, open_path) = (self.state.clone(), change.path.clone());

        h_flex()
            .id(("change", ix))
            .test_support()
            .w_full()
            .gap_2()
            .px_1()
            .py_1()
            .text_sm()
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(|this| this.bg(theme.sidebar_accent))
            .children(change.staged.map(|is_staged| {
                Checkbox::new(("stage", ix)).checked(is_staged).on_click(
                    move |is_staged, _, cx| {
                        // A click would open the diff as well.
                        cx.stop_propagation();
                        let (path, is_staged) = (staged_path.clone(), *is_staged);
                        staged_state.update(cx, |state, cx| {
                            state.set_staged(path, is_staged, cx)
                        });
                    },
                )
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .when(change.kind == ChangeKind::Deleted, |this| {
                        this.line_through()
                    })
                    .child(name),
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
            .children(change.lines.map(|LineCounts { added, removed }| {
                h_flex()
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
            .child(div().w_3().text_xs().text_color(color).child(letter))
            .on_click(move |_, _, cx| {
                open_state
                    .update(cx, |state, cx| state.open_diff(open_path.clone(), cx));
            })
    }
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
        let staged = git.changes.iter().filter(|it| it.is_staged()).count();
        let has_message = !self.message.read(cx).value().trim().is_empty();
        let is_busy = self.committing.is_some();
        let label = match staged {
            0 => "Commit".to_string(),
            1 => "Commit 1 file".to_string(),
            staged => format!("Commit {staged} files"),
        };

        let changes = git.changes.iter().enumerate();
        let changes = changes.map(|(ix, change)| self.change(ix, change, cx));
        v_flex()
            .size_full()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .text_sm()
                    .child(Icon::new(assets::IconName::GitBranch).small())
                    .child(div().truncate().child(branch_name(git))),
            )
            .child(
                div()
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
                    .label(label)
                    .loading(is_busy)
                    .disabled(staged == 0 || !has_message || is_busy)
                    .tooltip("Commit the checked files")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.commit(window, cx)),
                    ),
            )
            .child(message(format!("Changes · {}", git.changes.len()), cx))
            .child(
                div()
                    .id("changes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .w_full()
                            .when(git.changes.is_empty(), |this| {
                                this.child(message("The working tree is clean.", cx))
                            })
                            .children(changes),
                    ),
            )
            .into_any_element()
    }
}
