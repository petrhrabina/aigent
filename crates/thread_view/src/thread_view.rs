//! A conversation with a thread: the transcript, the message and the options of Claude.

mod composer;
mod diagram;
mod formula;
mod item;
mod markdown;
mod output;
mod pictures;
mod rows;
mod transcript;

use std::collections::HashMap;

use app_state::{AppState, Loadable, Slot, TranscriptChanged};
use domain::{Place, ThreadId, ThreadStatus, place};
use gpui_kit::component::{
    Icon, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{InputEvent, TextareaState},
    menu::{DropdownMenu, PopupMenuItem},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ui::{failed, loading, message};

use transcript::Transcript;

pub struct ThreadView {
    state: Entity<AppState>,
    input: Entity<TextareaState>,
    transcript: Entity<Transcript>,
    /// The thread that is shown. Everything below belongs to it and is dropped with another one.
    thread: Option<ThreadId>,
    /// The panel is in sight. When it opens, the cursor goes back to the field of the message.
    is_shown: bool,
    /// After opening one can type at once, but the field is shown only with the loaded
    /// conversation.
    wants_focus: bool,
    is_working: bool,
    /// The messages being written to the other threads.
    drafts: HashMap<ThreadId, SharedString>,
}

impl ThreadView {
    pub fn new(
        state: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 12)
                .submit_on_enter(true)
                .placeholder("Message Claude, Shift+Enter breaks the line")
        });
        cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
            // The send button changes by the text.
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        cx.observe_in(&state, window, |this, _, window, cx| {
            this.update_thread(window, cx);
        })
        .detach();
        // A streamed answer: only the transcript changes.
        cx.subscribe(&state, |this, state, _: &TranscriptChanged, cx| {
            if let Some(detail) = state.read(cx).thread.ready().cloned() {
                this.transcript.update(cx, |it, cx| it.show(&detail, cx));
            }
        })
        .detach();

        Self {
            transcript: cx.new(|cx| Transcript::new(state.clone(), cx)),
            state,
            input,
            thread: None,
            is_shown: false,
            wants_focus: false,
            is_working: false,
            drafts: HashMap::new(),
        }
    }

    /// Takes over the loaded conversation. Is called after each change of the state of the
    /// application.
    fn update_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let Some(id) = state.shown_thread().cloned() else {
            self.is_shown = false;
            return;
        };
        if !std::mem::replace(&mut self.is_shown, true) {
            self.wants_focus = true;
        }
        let detail = state.thread.ready().filter(|it| it.thread.id == id);
        let status = detail.map(|it| it.thread.status);
        let has_chat = detail.is_some_and(|it| it.chat.is_some());
        let detail = detail.cloned();

        if self.thread.as_ref() != Some(&id) {
            self.show_thread(id, window, cx);
            self.wants_focus = true;
        }
        if has_chat && std::mem::take(&mut self.wants_focus) {
            self.input.update(cx, |input, cx| input.focus(window, cx));
        }
        self.is_working = status == Some(ThreadStatus::Working);
        // During a new attempt after an error there is nothing for a while, then the transcript is made
        // anew.
        self.transcript.update(cx, |transcript, cx| match &detail {
            Some(detail) => transcript.show(detail, cx),
            None => transcript.clear(cx),
        });
        cx.notify();
    }

    fn show_thread(
        &mut self,
        id: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = self.drafts.remove(&id).unwrap_or_default();
        let written = self.input.read(cx).value();
        if let Some(previous) = self.thread.replace(id)
            && !written.is_empty()
        {
            self.drafts.insert(previous, written);
        }
        self.input
            .update(cx, |input, cx| input.set_value(draft, window, cx));
        self.transcript.update(cx, |it, cx| it.clear(cx));
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        let Some(thread) = self.thread.clone().filter(|_| !text.trim().is_empty())
        else {
            return;
        };
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.transcript.update(cx, |it, cx| it.scroll_to_end(cx));
        let sent = self.state.update(cx, |state, cx| {
            state.send_message(thread.clone(), text.clone(), cx)
        });
        cx.spawn_in(window, async move |this, cx| {
            // `AppState` has shown the error, the point here is that the message is not lost.
            if sent.await.is_err() {
                give_back(&this, thread, text, cx);
            }
        })
        .detach();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(thread) = self.thread.clone() {
            self.state
                .update(cx, |state, cx| state.stop_thread(thread, cx));
        }
    }

    fn take_queued(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.thread.clone() else {
            return;
        };
        let taken = self
            .state
            .update(cx, |state, cx| state.take_queued(thread.clone(), index, cx));
        cx.spawn_in(window, async move |this, cx| {
            // `AppState` has already shown the error, and the message stayed in the queue.
            if let Ok(text) = taken.await {
                give_back(&this, thread, text, cx);
            }
        })
        .detach();
    }

    /// Returns the text for editing. What was typed meanwhile stays below it.
    fn put_back(
        &mut self,
        thread: ThreadId,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_shown = self.thread.as_ref() == Some(&thread);
        let written = if is_shown {
            self.input.read(cx).value()
        } else {
            self.drafts.get(&thread).cloned().unwrap_or_default()
        };
        let text = if written.is_empty() {
            text
        } else {
            format!("{text}\n{written}")
        };
        if is_shown {
            self.input.update(cx, |input, cx| {
                input.set_value(text, window, cx);
                input.focus(window, cx);
            });
        } else {
            self.drafts.insert(thread, text.into());
        }
    }

    /// Where the thread runs and what can be done with it. Is drawn in the header of the panel.
    pub fn actions(&self, cx: &App) -> AnyElement {
        let state = self.state.read(cx);
        let Some(thread) = self.thread.as_ref().and_then(|id| state.find_thread(id))
        else {
            return Empty.into_any_element();
        };
        if let Some(worktree) = state.worktree_of(&thread.id) {
            // The main thread belongs to its worktree as long as that exists.
            return h_flex()
                .gap_1()
                .child(Icon::new(assets::IconName::GitBranch).small())
                .child(message(worktree.branch.clone(), cx))
                .into_any_element();
        }

        let place = place(thread, state.worktrees.items());
        let current = place.project().cloned();
        let targets: Vec<_> = std::iter::once((None, "No project".to_string()))
            .chain(
                state
                    .projects
                    .items()
                    .iter()
                    .filter(|project| !project.archived)
                    .map(|project| (Some(project.id.clone()), project.name.clone())),
            )
            .collect();
        let label = current
            .as_ref()
            .and_then(|project| state.find_project(project))
            .map_or_else(|| "Move to project".to_string(), |it| it.name.clone());
        // A thread in a worktree belongs where it runs and cannot be moved.
        let can_move = !matches!(place, Place::Worktree(..));
        let is_archived = thread.archived;
        let (move_state, archive_state) = (self.state.clone(), self.state.clone());
        let (moved, archived) = (thread.id.clone(), thread.id.clone());

        h_flex()
            .gap_1()
            .when(can_move, |this| {
                this.child(
                    Button::new("move-thread")
                        .small()
                        .ghost()
                        .label(label)
                        .tooltip("Project of the thread")
                        .dropdown_caret(true)
                        .dropdown_menu_with_anchor(
                            Anchor::TopRight,
                            move |menu, _, _| {
                                targets.iter().fold(menu, |menu, (id, name)| {
                                    let (state, thread, id) = (
                                        move_state.clone(),
                                        moved.clone(),
                                        id.clone(),
                                    );
                                    menu.item(
                                        PopupMenuItem::new(name.clone())
                                            .checked(id == current)
                                            .on_click(move |_, _, cx| {
                                                state.update(cx, |state, cx| {
                                                    state.assign_thread(
                                                        thread.clone(),
                                                        id.clone(),
                                                        cx,
                                                    );
                                                });
                                            }),
                                    )
                                })
                            },
                        ),
                )
            })
            .child(
                Button::new("archive-thread")
                    .small()
                    .ghost()
                    .map(|this| {
                        if is_archived {
                            this.icon(assets::IconName::ArchiveRestore)
                                .tooltip("Unarchive")
                        } else {
                            this.icon(assets::IconName::Archive).tooltip("Archive")
                        }
                    })
                    .on_click(move |_, _, cx| {
                        archive_state.update(cx, |state, cx| {
                            state.set_thread_archived(
                                archived.clone(),
                                !is_archived,
                                cx,
                            );
                        });
                    }),
            )
            .into_any_element()
    }
}

/// Returns the text to the message from a background task.
fn give_back(
    view: &WeakEntity<ThreadView>,
    thread: ThreadId,
    text: String,
    cx: &mut AsyncWindowContext,
) {
    let result = view.update_in(cx, |this, window, cx| {
        this.put_back(thread, text, window, cx);
    });
    if let Err(error) = result {
        tracing::warn!(%error, "the text was not returned, its window is closed");
    }
}

impl Render for ThreadView {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = self.state.read(cx);
        let detail = match &state.thread {
            Loadable::Loading => return loading(cx),
            Loadable::Failed(error) => {
                let state = self.state.clone();
                return failed("retry-thread", error, move |_, _, cx| {
                    state.update(cx, |state, cx| state.retry(Slot::Thread, cx));
                });
            }
            Loadable::Ready(detail) => detail,
        };

        v_flex()
            .size_full()
            .gap_3()
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .child(self.transcript.clone()),
            )
            .child(match &detail.chat {
                Some(chat) => self
                    .composer(&detail.thread.id, chat, cx)
                    .into_any_element(),
                None => message(
                    "This thread is on the disk. It can only be read, Claude is not connected.",
                    cx,
                ),
            })
            .into_any_element()
    }
}
