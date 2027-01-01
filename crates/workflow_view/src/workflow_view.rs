//! The page of a workflow: the graph of its steps, the open run with the Observatory and what its steps
//! gave, and the history of runs. The editor of a workflow and the form that starts a run.

mod agent_detail;
mod editor;
mod form;
mod graph;
mod menu;
mod observatory;
mod parts;
mod start;
mod state;
mod status;
mod timeline;
mod tools;

use std::collections::HashSet;

use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, StyledExt, WindowExt,
    alert::Alert,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, TestSupportExt, Window, assets, div, relative,
};
use loadable::Loadable;
use ui::{
    ago, code, confirm, dollars, failed, loading, message, row, seconds, section,
};
use window::{View, WindowState};
use workflow::{Run, RunId, State, Workflow, WorkflowId, Workflows};

use agent_detail::AgentDetail;
use graph::{Graph, graph};
use start::project_choice;
use state::change;

pub use editor::WorkflowEditor;
pub use start::open_start;
pub use status::run_icon;
use status::run_status;

pub struct WorkflowView {
    state: Entity<WindowState>,
    /// The workflow and the run the selection below belongs to.
    workflow: Option<WorkflowId>,
    run: Option<RunId>,
    /// The index of the step selected in the graph, the Observatory then shows only that one.
    selected_step: Option<usize>,
    /// The steps whose agents are hidden in the Observatory.
    collapsed_steps: HashSet<usize>,
    observatory_open: bool,
}

impl WorkflowView {
    pub fn new(state: Entity<WindowState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this, state, cx| {
            let workflow = match &state.read(cx).view {
                View::Workflow(workflow) => Some(workflow.clone()),
                _ => None,
            };
            // The indexes of steps hold for one workflow only, and it can be changed between two runs.
            let workflows = state.read(cx).workflows();
            let run = workflows.and_then(|it| it.read(cx).open_id().cloned());
            if this.workflow != workflow || this.run != run {
                this.workflow = workflow;
                this.run = run;
                this.selected_step = None;
                this.collapsed_steps.clear();
            }
            cx.notify();
        })
        .detach();
        Self {
            state,
            workflow: None,
            run: None,
            selected_step: None,
            collapsed_steps: HashSet::new(),
            observatory_open: true,
        }
    }

    /// Writes down an action that changes only this page.
    fn note(&self, action: &str, detail: impl std::fmt::Display, cx: &App) {
        self.state.read(cx).note(action, detail);
    }

    /// Shows in the side panel what an agent did.
    fn open_agent(
        &mut self,
        step: usize,
        agent: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.state.read(cx);
        let workflows = state.workflows();
        let Some(run) = workflows.and_then(|it| it.read(cx).open_id().cloned())
        else {
            return;
        };
        state.note("open agent", format!("{run}, step {step}, agent {agent}"));
        let state = self.state.clone();
        let detail = cx.new(|cx| AgentDetail::new(state, run, step, agent, cx));

        window.open_sheet(cx, move |sheet, _, cx| {
            sheet
                .size(relative(0.45))
                .title(detail.read(cx).title(cx))
                .child(detail.clone())
        });
    }

    /// `is_known` is whether it is in the list, one that was removed has only its runs.
    fn header(
        &self,
        workflow: &Workflow,
        run: Option<&Run>,
        is_known: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        h_flex()
            .w_full()
            .items_start()
            .justify_between()
            .gap_4()
            .child(
                v_flex()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_2xl()
                            .font_semibold()
                            .child(workflow.name.clone()),
                    )
                    .child(message(workflow.description.clone(), cx))
                    .when(!is_known, |this| {
                        this.child(message(
                            "The workflow was removed, its runs stay.",
                            cx,
                        ))
                    }),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .when(is_known, |this| this.children(self.manage(workflow)))
                    .children(self.actions(workflow, run, is_known, cx)),
            )
    }

    /// The buttons that change the workflow itself.
    fn manage(&self, workflow: &Workflow) -> Vec<Button> {
        let button = |id, icon, tooltip: &'static str| {
            Button::new(id).small().ghost().icon(icon).tooltip(tooltip)
        };
        let id = || (self.state.clone(), workflow.id.clone());
        let (editing, edited) = id();
        let (copying, copied) = id();
        let (removing, removed) = id();
        let name = workflow.name.clone();
        vec![
            button(
                "edit-workflow",
                assets::IconName::Pencil,
                "Edit the workflow",
            )
            .on_click(move |_, _, cx| {
                editing.update(cx, |state, cx| {
                    state.edit_workflow(edited.clone(), cx);
                });
            }),
            button(
                "copy-workflow",
                assets::IconName::Copy,
                "Make a new workflow that begins as this one",
            )
            .on_click(move |_, _, cx| {
                copying.update(cx, |state, cx| {
                    state.copy_workflow(copied.clone(), cx);
                });
            }),
            button(
                "remove-workflow",
                assets::IconName::Trash,
                "Remove the workflow, its runs stay",
            )
            .on_click(move |_, window, cx| {
                let (state, id) = (removing.clone(), removed.clone());
                let what = format!(
                    "{name} cannot be brought back. Its runs stay, also one that goes on now."
                );
                confirm(
                    "Remove the workflow?",
                    what,
                    "Remove",
                    move |cx| {
                        change(&state, cx, |it, cx| it.remove(id.clone(), cx));
                    },
                    window,
                    cx,
                );
            }),
        ]
    }

    /// Stop while the run goes on, or else Start, and Archive for one that has ended.
    fn actions(
        &self,
        workflow: &Workflow,
        run: Option<&Run>,
        is_known: bool,
        cx: &Context<Self>,
    ) -> Vec<Button> {
        let state = self.state.clone();
        if let Some(run) = run.filter(|run| run.state == State::Running) {
            let id = run.id.clone();
            return vec![
                Button::new("stop-run")
                    .small()
                    .danger()
                    .label("Stop")
                    .tooltip("Stop the run. What it has cost is paid, it cannot go on later")
                    .on_click(move |_, _, cx| {
                        change(&state, cx, |it, cx| it.stop(id.clone(), cx));
                    }),
            ];
        }
        let archive = run.filter(|run| !run.archived).map(|run| {
            let (state, id) = (state.clone(), run.id.clone());
            Button::new("archive-run")
                .small()
                .label("Archive")
                .tooltip("Put this run away, it stays in the history")
                .on_click(move |_, _, cx| {
                    change(&state, cx, |it, cx| it.archive(id.clone(), cx));
                })
        });
        let has_project = state.read(cx).run_project.is_some();
        let id = workflow.id.clone();
        let start = is_known.then(|| {
            Button::new("start-run")
                .small()
                .primary()
                .icon(assets::IconName::Play)
                .label("Start…")
                .disabled(!has_project)
                .tooltip("Say with what it starts, and see what it can cost")
                .on_click(move |_, _, cx| {
                    state.update(cx, |state, cx| state.ask_to_start(id.clone(), cx));
                })
        });
        archive.into_iter().chain(start).collect()
    }

    /// The state of the whole run, the finished steps, the time, the price, and at the end the
    /// result or the error.
    fn summary(run: &Run, cx: &Context<Self>) -> impl IntoElement + use<> {
        let done = run
            .steps
            .iter()
            .filter(|step| step.state == State::Done)
            .count();
        let result = (run.state == State::Done).then(|| run.workflow.result.clone());

        v_flex()
            .w_full()
            .gap_3()
            .child(
                run_status(run)
                    .text_sm()
                    .child(format!("{done}/{} steps", run.steps.len()))
                    .children(result.map(|result| message(result, cx))),
            )
            .children(run.failure().map(|(step, error)| {
                Alert::error("run-error", error.to_string())
                    .title(format!("The step {} failed", step.name))
            }))
    }

    /// What the run was given, or what the selected step gave and why it failed.
    fn data(&self, run: &Run, cx: &Context<Self>) -> Option<AnyElement> {
        let json = |id: &str, value: &serde_json::Value| {
            code(format!("{id}-{}", run.id), "json", &format!("{value:#}"))
        };
        let Some(ix) = self.selected_step else {
            let input = run.input.as_ref()?;
            let input =
                section("The run was given", div(), json("run-input", input));
            return Some(input.into_any_element());
        };
        let (step, of) = (run.steps.get(ix)?, run.workflow.steps.get(ix)?);
        let output = match &step.output {
            Some(output) => json("step-output", output).into_any_element(),
            None => message(
                match step.state {
                    State::Waiting => "The step has not begun.",
                    State::Running => "The step has given nothing yet.",
                    _ => "The step gave nothing.",
                },
                cx,
            ),
        };
        let cost =
            format!("{} · {}", seconds(step.elapsed), dollars(step.cost_usd()));
        Some(
            v_flex()
                .id("step-data")
                .w_full()
                .gap_2()
                .child(
                    h_flex()
                        .gap_3()
                        .child(div().font_semibold().child(of.name.clone()))
                        .child(message(cost, cx)),
                )
                .children(step.error.clone().map(|error| {
                    Alert::error("step-error", error).title("The step failed")
                }))
                .child(output)
                .test_support()
                .into_any_element(),
        )
    }

    /// The runs of this workflow over the selected project, the archived ones too.
    fn history(
        &self,
        workflow: &Workflow,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.state.read(cx);
        let open = state.workflows()?.read(cx).open_id();
        let runs: Vec<_> = state
            .runs_of(state.run_project.as_ref()?, cx)
            .into_iter()
            .filter(|run| run.workflow.id == workflow.id)
            .collect();
        if runs.is_empty() {
            return None;
        }

        let rows = runs.into_iter().map(|run| {
            let (state_entity, id) = (self.state.clone(), run.id.clone());
            let is_open = open == Some(&run.id);
            row(SharedString::from(run.id.to_string()), cx)
                .cursor_pointer()
                .hover(|this| this.bg(cx.theme().muted))
                .when(is_open, |this| this.border_color(cx.theme().primary))
                .child(run_status(run))
                .child(div().flex_1())
                .when(run.archived, |this| this.child(message("Archived", cx)))
                .child(message(ago(run.started), cx))
                .on_click(move |_, _, cx| {
                    state_entity
                        .update(cx, |state, cx| state.open_run(id.clone(), cx));
                })
        });
        let rows = v_flex().gap_1().children(rows);
        Some(section("History", div(), rows).into_any_element())
    }
}

impl Render for WorkflowView {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = self.state.read(cx);
        let page = div().id("workflow").size_full().overflow_y_scroll();
        let Some(workflows) = state.workflows() else {
            return page;
        };
        let retry = || {
            let workflows = workflows.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                workflows.update(cx, Workflows::retry);
            }
        };
        let workflows = workflows.read(cx);

        let id = self.workflow.as_ref();
        let known = id.and_then(|id| workflows.find(id)).cloned();
        let run = workflows.open_run();
        let run = run.filter(|run| Some(&run.workflow.id) == id);
        let of_run = run.map(|run| run.workflow.clone());
        // The steps of a run are those that the workflow had when it started.
        let Some(workflow) = of_run.or(known.clone()) else {
            return page.child(match workflows.list() {
                Loadable::Failed(error) => failed("retry-workflows", error, retry()),
                Loadable::Loading => loading(cx),
                Loadable::Ready(_) => message("The workflow does not exist.", cx),
            });
        };
        let has_no_project =
            state.run_project.is_none() && state.projects(cx).ready().is_some();
        let (view, count) = (cx.entity(), workflow.steps.len());
        let steps = graph(
            Graph {
                workflow: &workflow,
                run,
                selected: self.selected_step.filter(|ix| *ix < count),
            },
            // A click shows only that step in the Observatory, another click shows all again.
            move |ix, _, cx| {
                view.update(cx, |this, cx| {
                    this.note("select step", ix, cx);
                    let is_selected = this.selected_step == Some(ix);
                    this.selected_step = (!is_selected).then_some(ix);
                    cx.notify();
                });
            },
            cx,
        );
        let is_known = known.is_some();
        let named = known.as_ref().unwrap_or(&workflow);
        let only = named.project.as_ref();
        let whole_failed = workflows.whole().error().filter(|_| run.is_some());

        page.child(
            v_flex()
                .w_full()
                .gap_4()
                .child(self.header(named, run, is_known, cx))
                .child(h_flex().child(project_choice(
                    "run-project",
                    &self.state,
                    only,
                    cx,
                )))
                .when(has_no_project, |this| {
                    this.child(message(
                        "A workflow runs over a project. Create one in the sidebar first.",
                        cx,
                    ))
                })
                .children(
                    workflows
                        .runs()
                        .error()
                        .map(|error| failed("retry-runs", error, retry())),
                )
                .children(run.map(|run| Self::summary(run, cx)))
                .children(
                    whole_failed
                        .map(|error| failed("retry-run", error, retry())),
                )
                .child(steps)
                .children(run.and_then(|run| self.data(run, cx)))
                .children(run.map(|run| self.observatory(run, cx)))
                .children(self.history(named, cx)),
        )
    }
}
