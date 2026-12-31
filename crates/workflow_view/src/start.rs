//! The start of a run: with what, over what, and the most that it can cost. Every start in the window goes
//! through it.

use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme, Disableable, StyledExt, WindowExt,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, Role, StatefulInteractiveElement, Styled, Task,
    TestSupportExt, Window, div, rems,
};
use project::ProjectId;
use ui::message;
use window::{WindowState, update};
use workflow::{Workflow, WorkflowId};

use crate::editor::price;
use crate::form::SchemaForm;
use crate::menu::{Choice, choose};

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
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let input = workflow.input.as_ref();
        let input = input.map(|it| {
            cx.new(|cx| SchemaForm::new("start", &it.schema, None, window, cx))
        });
        StartForm {
            state,
            workflow,
            input,
            error: None,
            starting: None,
        }
    });
    window.open_dialog(cx, move |dialog, window, _| {
        dialog
            .title(title.clone())
            .w(rems(32.5).to_pixels(window.rem_size()))
            .child(form.clone())
    });
}

impl StartForm {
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
            tracing::warn!("a workflow cannot start without a project");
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

/// The project and the worktree that a run works over.
fn target(
    state: &Entity<WindowState>,
    only: Option<&ProjectId>,
    cx: &App,
) -> impl IntoElement + use<> {
    let data = state.read(cx);
    let project = data.run_project.as_ref();
    let worktree = data.run_worktree.as_ref();
    let worktrees = project.into_iter().flat_map(|it| data.worktrees_of(it, cx));
    let worktrees = worktrees.filter(|it| !it.missing);
    let worktrees = worktrees.map(|it| (Some(it.id.clone()), it.name.clone()));
    let worktrees: Vec<_> = [(None, "Main folder".to_string())]
        .into_iter()
        .chain(worktrees)
        .collect();
    let chosen = worktrees.iter().find(|(id, _)| id.as_ref() == worktree);
    let chosen = chosen.unwrap_or(&worktrees[0]).1.clone();
    let choices = worktrees.iter().map(|(id, name)| {
        let (state, id) = (state.clone(), id.clone());
        Choice::new(name, id.as_ref() == worktree, move |_, cx| {
            state.update(cx, |state, cx| state.select_run_worktree(id.clone(), cx));
        })
    });
    h_flex()
        .gap_2()
        .flex_wrap()
        .child(project_choice("start-project", state, only, cx))
        .child(choose(
            "start-worktree",
            chosen,
            "Choose the folder that the run works in",
            choices.collect(),
        ))
}

/// The project of the next run, which is also that whose runs the page shows. `only` is that of a workflow
/// that belongs to it.
pub(crate) fn project_choice(
    id: &'static str,
    state: &Entity<WindowState>,
    only: Option<&ProjectId>,
    cx: &App,
) -> AnyElement {
    let data = state.read(cx);
    let chosen = data.run_project.as_ref();
    let label = chosen.and_then(|it| data.find_project(it, cx));
    let label = label.map_or("No project".to_string(), |it| it.name.clone());
    let projects = data
        .projects(cx)
        .items()
        .iter()
        .filter(|it| !it.archived && only.is_none_or(|only| *only == it.id));
    let choices = projects.map(|project| {
        let (state, id) = (state.clone(), project.id.clone());
        Choice::new(&project.name, chosen == Some(&project.id), move |_, cx| {
            state.update(cx, |state, cx| state.select_run_project(id.clone(), cx));
        })
    });
    let tooltip = "Choose the project that the workflow runs over";
    choose(id, label, tooltip, choices.collect()).into_any_element()
}

impl Render for StartForm {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_starting = self.starting.is_some();
        let has_project = self.state.read(cx).run_project.is_some();
        let most = self.workflow.max_cost_usd();
        let agents = self.workflow.steps.iter().flat_map(|it| &it.agents);
        let costs = format!("{}.", price(most));
        let has_agents = agents.count() > 0;

        v_flex()
            .gap_4()
            .child(message(self.workflow.description.clone(), cx))
            .child(target(&self.state, self.workflow.project.as_ref(), cx))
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
            .when(!has_project, |this| {
                this.child(message(
                    "A workflow runs over a project. Create one in the sidebar first.",
                    cx,
                ))
            })
            .children(self.error.clone().map(|error| {
                div()
                    .id("start-error")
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
                            .disabled(!has_project)
                            .tooltip("Start the run and agree to its price")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start(window, cx);
                            })),
                    ),
            )
    }
}
