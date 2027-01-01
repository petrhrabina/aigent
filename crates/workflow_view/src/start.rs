//! The start of a run: with what, where, and the most that it can cost. Every start in the window goes
//! through it.

use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme, StyledExt, WindowExt,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, AppContext, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, Role, StatefulInteractiveElement, Styled, Task,
    TestSupportExt, Window, div, rems,
};
use ui::message;
use window::{WindowState, update};
use workflow::{Workflow, WorkflowId};

use crate::editor::price;
use crate::form::SchemaForm;

struct StartForm {
    state: Entity<WindowState>,
    /// As it was when the user was told its price.
    workflow: Arc<Workflow>,
    input: Option<Entity<SchemaForm>>,
    /// Why it was not started. The form stays, so that it can be mended.
    error: Option<String>,
    starting: Option<Task<()>>,
}

/// Opens the form in a dialog. It closes once the run has begun.
pub fn open_start(
    state: Entity<WindowState>,
    workflow: &WorkflowId,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(workflow) = state.read(cx).find_workflow(workflow, cx).cloned() else {
        tracing::warn!(%workflow, "a workflow that is not in the list cannot start");
        return;
    };
    let title = format!("Start {}", workflow.name);
    let form = cx.new(|cx| {
        cx.observe_in(&state, window, |this: &mut StartForm, _, window, cx| {
            this.follow_pages(window, cx);
            cx.notify();
        })
        .detach();
        let input = workflow.input.as_ref();
        let input = input.map(|it| {
            cx.new(|cx| SchemaForm::new("start", &it.schema, None, window, cx))
        });
        let form = StartForm {
            state,
            workflow,
            input,
            error: None,
            starting: None,
        };
        form.follow_pages(window, cx);
        form
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .title(title.clone())
            .w(rems(32.5).to_pixels(window.rem_size()))
            .child(form.clone())
    });
}

impl StartForm {
    fn follow_pages(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.input {
            input.update(cx, |it, cx| it.follow_pages(&self.state, window, cx));
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.starting.is_some() {
            return;
        }
        let input = self.input.as_ref().map(|it| it.read(cx));
        self.error = input.and_then(|it| it.unusable(cx));
        if self.error.is_some() {
            return cx.notify();
        }
        let input = input.and_then(|it| it.value(cx));
        let (id, most) = (self.workflow.id.clone(), self.workflow.max_cost_usd());
        let started = self
            .state
            .update(cx, |state, cx| state.start_run(id, input, most, cx));
        let Some(started) = started else {
            tracing::warn!("a workflow cannot start in a window without them");
            return;
        };
        self.starting = Some(cx.spawn_in(window, async move |this, cx| {
            let error = started.await.err();
            let has_begun = error.is_none();
            update(&this, cx, |this, cx| {
                this.starting = None;
                this.error = error.map(|error| error.to_string());
                cx.notify();
            });
            if has_begun && let Err(error) = cx.update(WindowExt::close_dialog) {
                tracing::debug!(%error, "the run began after its window was closed");
            }
        }));
        cx.notify();
    }
}

impl Render for StartForm {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_starting = self.starting.is_some();
        // The next run works there, see `WindowState::start_run`.
        let workspace = self.state.read(cx).workspace.as_ref();
        let folder = workspace.map(|it| it.cwd.display().to_string());
        let most = self.workflow.max_cost_usd();
        let agents = self.workflow.steps.iter().flat_map(|it| &it.agents);
        let costs = format!("{}.", price(most));
        let has_agents = agents.count() > 0;

        v_flex()
            .gap_4()
            .child(message(self.workflow.description.clone(), cx))
            .children(folder.map(|folder| {
                message(format!("It works in {folder}."), cx)
            }))
            .children(self.input.clone())
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .id("start-price")
                            .role(Role::Label)
                            .aria_label(costs.clone())
                            .test_support()
                            .font_semibold()
                            .child(costs),
                    )
                    .when(has_agents, |this| {
                        this.child(message(
                            "Claude looks at the price between its turns, so the last one can go \
                             a little over. A run that is stopped or fails is paid up to then and \
                             cannot go on later.",
                            cx,
                        ))
                    }),
            )
            .children(self.error.clone().map(|error| {
                div()
                    .id("start-error")
                    .role(Role::Label)
                    .aria_label(error.clone())
                    .test_support()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error)
            }))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-start")
                            .label("Cancel")
                            .tooltip("Start nothing")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("confirm-start")
                            .primary()
                            .label("Start")
                            .loading(is_starting)
                            .tooltip("Start the run and agree to its price")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start(window, cx);
                            })),
                    ),
            )
    }
}
