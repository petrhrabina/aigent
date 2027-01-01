//! A conversation with a thread: the transcript, the message and the options of Claude.

mod composer;
mod context;
mod glide;
mod item;
mod messages;
mod names;
mod output;
mod presets;
mod queue;
mod request;
mod rows;
mod state;
mod status;

use crate::state::change;
use loadable::Loadable;
use std::collections::HashMap;

use gpui_kit::component::{
    Icon, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{InputEvent, TextareaState},
    menu::{DropdownMenu, PopupMenuItem},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Anchor, AnyElement, App, AppContext, AsyncWindowContext, Context, Empty, Entity,
    Focusable, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    Styled, Task, WeakEntity, Window, assets, div,
};
use thread::{
    Event, Place, SendMode, Thread, ThreadDetail, ThreadId, ThreadStatus, Threads,
    place,
};
use ui::{Field, failed, loading, message, open_form};
use window::WindowState;

pub use status::thread_icon;

use messages::Transcript;
use request::{AllowRequest, AllowRequestAlways, CONTEXT, DenyRequest, RequestView};

#[expect(
    clippy::struct_excessive_bools,
    reason = "the panel, the field and Claude change them apart from each other"
)]
pub struct ThreadView {
    state: Entity<WindowState>,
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
    /// What Claude asks about.
    request: Option<Entity<RequestView>>,
    /// The draft that was kept with the thread is not in the field yet.
    wants_draft: bool,
    /// The messages being written to the other threads, those that were shown here.
    drafts: HashMap<ThreadId, SharedString>,
}

impl ThreadView {
    pub fn new(
        state: Entity<WindowState>,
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
            InputEvent::PressEnter { shift: false, .. } => {
                this.send(SendMode::AfterTurn, window, cx);
            }
            InputEvent::Change => {
                this.keep_draft(cx);
                // The send button changes by the text.
                cx.notify();
            }
            _ => {}
        })
        .detach();
        cx.observe_in(&state, window, |this, _, window, cx| {
            this.update_thread(window, cx);
            // The window keeps the thread as it was drawn until it is told of a change.
            cx.notify();
        })
        .detach();
        if let Some(threads) = state.read(cx).threads().cloned() {
            cx.subscribe_in(&threads, window, |this, threads, event, window, cx| {
                match event {
                    Event::Returned { thread, text } => {
                        this.put_back(thread.clone(), text.clone(), window, cx);
                    }
                    // A streamed answer: only the transcript changes.
                    Event::Said => {
                        let detail = threads.read(cx).detail().ready().cloned();
                        if let Some(detail) = detail {
                            this.transcript
                                .update(cx, |it, cx| it.show(&detail, cx));
                        }
                    }
                    _ => {}
                }
            })
            .detach();
        }

        Self {
            transcript: cx.new(|cx| Transcript::new(state.clone(), cx)),
            state,
            input,
            thread: None,
            is_shown: false,
            wants_focus: false,
            is_working: false,
            request: None,
            wants_draft: false,
            drafts: HashMap::new(),
        }
    }

    /// Takes over the loaded conversation. Is called after each change of the state of the
    /// application.
    fn update_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let Some(id) = state.shown_thread().cloned() else {
            self.is_shown = false;
            // The window takes the focus over. In a field that is not drawn no key would work.
            if self.input.focus_handle(cx).is_focused(window) {
                window.blur(cx);
            }
            return;
        };
        let was_shown = std::mem::replace(&mut self.is_shown, true);
        let detail = state.conversation(cx).filter(|it| it.thread.id == id);
        let status = detail.map(|it| it.thread.status);
        let has_chat = detail.is_some_and(|it| it.chat.is_some());
        let detail = detail.cloned();

        if !was_shown {
            self.wants_focus = true;
            self.transcript.read(cx).rest();
        }
        if self.thread.as_ref() != Some(&id) {
            self.show_thread(id, window, cx);
            self.wants_focus = true;
        }
        if let Some(detail) = &detail
            && std::mem::take(&mut self.wants_draft)
            && self.input.read(cx).value().is_empty()
        {
            let draft = detail.draft.clone();
            self.input
                .update(cx, |input, cx| input.set_value(draft, window, cx));
        }
        self.update_request(detail.as_ref(), window, cx);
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

    /// Shows the first of what Claude asks about. One that is shown already stays, with the answer that is
    /// being written.
    fn update_request(
        &mut self,
        detail: Option<&ThreadDetail>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let requests = detail.and_then(|it| {
            let requests = &it.chat.as_ref()?.requests;
            Some((&it.thread.id, requests.first()?, requests.len() - 1))
        });
        let shown = self.request.as_ref();
        if let (Some(shown), Some((thread, first, others))) = (shown, requests)
            && shown.read(cx).is_of(thread, first)
        {
            shown.update(cx, |view, cx| view.set_others(others, cx));
            return;
        }
        // In a field that is gone no key would work.
        if shown.is_some_and(|it| it.read(cx).has_focus(window, cx)) {
            self.wants_focus = true;
        }
        self.request = requests.map(|(thread, first, others)| {
            let (state, thread) = (self.state.clone(), thread.clone());
            let first = first.clone();
            cx.new(|cx| {
                let mut view = RequestView::new(state, thread, first, window, cx);
                view.set_others(others, cx);
                view
            })
        });
    }

    fn show_thread(
        &mut self,
        id: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = self.drafts.remove(&id);
        // Only the first time, later what was written here is newer.
        self.wants_draft = draft.is_none();
        let draft = draft.unwrap_or_default();
        let written = self.input.read(cx).value();
        if let Some(previous) = self.thread.replace(id) {
            self.drafts.insert(previous, written);
        }
        self.input
            .update(cx, |input, cx| input.set_value(draft, window, cx));
        self.transcript.update(cx, Transcript::clear);
    }

    /// What is in the field is kept, so that it is there after a restart.
    fn keep_draft(&mut self, cx: &mut Context<Self>) {
        let Some(thread) = self.thread.clone() else {
            return;
        };
        let text = self.input.read(cx).value().to_string();
        change(&self.state, cx, |it, cx| it.keep_draft(thread, text, cx));
    }

    fn send(&mut self, mode: SendMode, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        let Some(thread) = self.thread.clone().filter(|_| !text.trim().is_empty())
        else {
            return;
        };
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.transcript.update(cx, Transcript::scroll_to_end);
        let sent = change(&self.state, cx, |it, cx| {
            it.send(thread.clone(), text.clone(), mode, cx)
        });
        let Some(sent) = sent else { return };
        cx.spawn_in(window, async move |this, cx| {
            // The window has shown the error, the point here is that the message is not lost.
            if sent.await.is_err() {
                give_back(&this, thread, text, cx);
            }
        })
        .detach();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(thread) = self.thread.clone() {
            change(&self.state, cx, |it, cx| it.stop(thread, cx));
        }
    }

    /// Asks for a change of the queue of the shown thread.
    pub(crate) fn change_queue(
        &self,
        cx: &mut Context<Self>,
        how: impl FnOnce(&mut Threads, ThreadId, &mut Context<Threads>),
    ) {
        if let Some(thread) = self.thread.clone() {
            change(&self.state, cx, |it, cx| how(it, thread, cx));
        }
    }

    pub(crate) fn edit_queued(
        &mut self,
        message: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.thread.clone() else {
            return;
        };
        let taken = change(&self.state, cx, |it, cx| {
            it.take_queued(thread.clone(), message, cx)
        });
        let Some(taken) = taken else { return };
        cx.spawn_in(window, async move |this, cx| {
            // The window has already shown the error, and the message stayed in the queue.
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
        let has_panel = self.is_shown;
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
                // Written and not set, so that the cursor is at its end. The field tells of it, which keeps
                // the draft.
                input.set_value("", window, cx);
                input.insert(text, window, cx);
                if has_panel {
                    input.focus(window, cx);
                }
            });
        } else {
            self.drafts.insert(thread.clone(), text.clone().into());
            change(&self.state, cx, |it, cx| it.keep_draft(thread, text, cx));
        }
    }

    /// Where the thread runs and what can be done with it. Is drawn in the header of the panel.
    pub fn actions(&self, cx: &App) -> AnyElement {
        let state = self.state.read(cx);
        let Some(thread) = self
            .thread
            .as_ref()
            .and_then(|id| state.find_thread(id, cx))
        else {
            return Empty.into_any_element();
        };
        if let Some(worktree) = state.worktree_of(&thread.id, cx) {
            // The main thread belongs to its worktree as long as that exists.
            return h_flex()
                .gap_1()
                .child(Icon::new(assets::IconName::GitBranch).small())
                .child(message(worktree.branch.clone(), cx))
                .into_any_element();
        }

        let place = place(thread, state.worktrees(cx).items());
        let current = place.project().cloned();
        let targets: Vec<_> = std::iter::once((None, "No project".to_string()))
            .chain(
                state
                    .projects(cx)
                    .items()
                    .iter()
                    .filter(|project| !project.archived)
                    .map(|project| (Some(project.id.clone()), project.name.clone())),
            )
            .collect();
        let label = current
            .as_ref()
            .and_then(|project| state.find_project(project, cx))
            .map_or_else(|| "Move to project".to_string(), |it| it.name.clone());
        // A thread in a worktree belongs where it runs and cannot be moved.
        let can_move =
            !matches!(place, Place::Worktree(..)) && state.workspace.is_some();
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
                                                change(&state, cx, |it, cx| {
                                                    it.move_to(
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
            .child(self.rename_button(thread))
            .child(
                Button::new("archive-thread")
                    .small()
                    .ghost()
                    .map(|this| {
                        if is_archived {
                            this.icon(assets::IconName::ArchiveRestore)
                                .tooltip("Take the thread back from the archive")
                        } else {
                            this.icon(assets::IconName::Archive)
                                .tooltip("Archive the thread")
                        }
                    })
                    .on_click(move |_, _, cx| {
                        change(&archive_state, cx, |it, cx| {
                            it.put_away(archived.clone(), !is_archived, cx);
                        });
                    }),
            )
            .into_any_element()
    }
}

impl ThreadView {
    fn rename_button(&self, thread: &Thread) -> impl IntoElement + use<> {
        let (state, id, title) =
            (self.state.clone(), thread.id.clone(), thread.title.clone());
        Button::new("rename-thread")
            .small()
            .ghost()
            .icon(assets::IconName::Pencil)
            .tooltip("Rename the thread")
            .on_click(move |_, window, cx| {
                state.read(cx).note("open form", "rename thread");
                let field = Field {
                    label: "Name",
                    placeholder: "",
                    value: title.clone(),
                };
                let (state, id) = (state.clone(), id.clone());
                open_form(
                    "Rename thread",
                    "Rename",
                    vec![field],
                    move |mut values, cx| {
                        let title = values.pop().unwrap_or_default();
                        let renamed = change(&state, cx, |it, cx| {
                            it.retitle(id.clone(), title, cx)
                        });
                        renamed.unwrap_or_else(|| Task::ready(Ok(())))
                    },
                    window,
                    cx,
                );
            })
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
        ui::built("thread");
        let state = self.state.read(cx);
        let Some(threads) = state.threads() else {
            return Empty.into_any_element();
        };
        let detail = match threads.read(cx).detail() {
            Loadable::Loading => return loading(cx),
            Loadable::Failed(error) => {
                let state = self.state.clone();
                return failed("retry-thread", error, move |_, _, cx| {
                    state.update(cx, WindowState::retry_threads);
                });
            }
            Loadable::Ready(detail) => detail,
        };

        let request = self.request.clone();
        v_flex()
            .size_full()
            .gap_3()
            .when_some(request, |this, request| {
                let (always, no) = (request.clone(), request.clone());
                this.key_context(CONTEXT)
                    .on_action(move |_: &AllowRequest, window, cx| {
                        request.update(cx, |it, cx| it.allow(true, window, cx));
                    })
                    .on_action(move |_: &AllowRequestAlways, _, cx| {
                        always.update(cx, |it, cx| it.allow_always(true, cx));
                    })
                    .on_action(move |_: &DenyRequest, _, cx| {
                        no.update(cx, |it, cx| it.deny(cx));
                    })
            })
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
