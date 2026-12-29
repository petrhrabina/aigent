//! The page of a workflow: what it runs over, the graph of steps, the Observatory and the history
//! of runs.

mod agent_detail;
mod graph;
mod observatory;
mod timeline;

use std::collections::HashSet;

use app_state::{AppState, Loadable, Slot, View};
use domain::{Run, State, Workflow, WorkflowId};
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, StyledExt, WindowExt,
    alert::Alert,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
    tag::Tag,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ui::{ago, failed, loading, message, row, run_status, section};

use agent_detail::AgentDetail;

pub struct WorkflowView {
    state: Entity<AppState>,
    /// The workflow the selection below belongs to.
    workflow: Option<WorkflowId>,
    /// The index of the step selected in the graph, the Observatory then shows only that one.
    selected_step: Option<usize>,
    /// The steps whose agents are hidden in the Observatory.
    collapsed_steps: HashSet<usize>,
    observatory_open: bool,
}

impl WorkflowView {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |this, state, cx| {
            let workflow = match &state.read(cx).view {
                View::Workflow(workflow) => Some(workflow.clone()),
                _ => None,
            };
            // The indexes of steps hold for one workflow only.
            if this.workflow != workflow {
                this.workflow = workflow;
                this.selected_step = None;
                this.collapsed_steps.clear();
            }
            cx.notify();
        })
        .detach();
        Self {
            state,
            workflow: None,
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
        let Some(run) = state.run.clone() else {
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

    fn header(
        &self,
        workflow: &Workflow,
        run: Option<&Run>,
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
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_semibold()
                                    .child(workflow.name.clone()),
                            )
                            .child(Tag::secondary().small().child("Simulation")),
                    )
                    .child(message(workflow.description.clone(), cx)),
            )
            .child(self.actions(run, cx))
    }

    /// The buttons by the state: Stop while it runs, or else Start, and Archive for a finished run.
    fn actions(
        &self,
        run: Option<&Run>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let state = self.state.clone();
        let has_project = state.read(cx).run_project.is_some();
        let buttons = h_flex().flex_shrink_0().gap_2();

        let Some(run) = run.filter(|run| !run.archived) else {
            return buttons.child(
                Button::new("start-run")
                    .small()
                    .primary()
                    .icon(assets::IconName::Play)
                    .label("Start")
                    .tooltip("Run the workflow in the chosen project and folder")
                    .disabled(!has_project)
                    .on_click(move |_, _, cx| {
                        state.update(cx, |state, cx| state.start_run(cx))
                    }),
            );
        };

        let id = run.id.clone();
        if run.state == State::Running {
            buttons.child(
                Button::new("stop-run")
                    .small()
                    .danger()
                    .label("Stop")
                    .tooltip("End the run and its agents")
                    .on_click(move |_, _, cx| {
                        state.update(cx, |state, cx| state.stop_run(id.clone(), cx));
                    }),
            )
        } else {
            buttons.child(
                Button::new("archive-run")
                    .small()
                    .label("Archive")
                    .tooltip(
                        "Moves this run to the history so that a new one can start",
                    )
                    .on_click(move |_, _, cx| {
                        state.update(cx, |state, cx| {
                            state.archive_run(id.clone(), cx)
                        });
                    }),
            )
        }
    }

    /// The project and the worktree the workflow will run over.
    fn target(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let state = self.state.read(cx);
        let project = state.run_project.clone();
        let project_name = project
            .as_ref()
            .and_then(|id| state.find_project(id))
            .map_or_else(|| "No project".to_string(), |it| it.name.clone());
        let projects: Vec<_> = state
            .projects
            .items()
            .iter()
            .filter(|project| !project.archived)
            .map(|project| (project.id.clone(), project.name.clone()))
            .collect();

        let worktree = state.run_worktree.clone();
        let worktrees: Vec<_> = std::iter::once((None, "Main folder".to_string()))
            .chain(
                project
                    .iter()
                    .flat_map(|project| state.worktrees_of(project))
                    .map(|worktree| {
                        (Some(worktree.id.clone()), worktree.name.clone())
                    }),
            )
            .collect();
        let worktree_name = worktrees
            .iter()
            .find(|(id, _)| *id == worktree)
            .map_or_else(|| "Main folder".to_string(), |(_, name)| name.clone());

        let (project_state, worktree_state) =
            (self.state.clone(), self.state.clone());
        h_flex()
            .gap_2()
            .flex_wrap()
            .child(
                Button::new("run-project")
                    .small()
                    .outline()
                    .label(project_name)
                    .tooltip("The project that the workflow runs for")
                    .disabled(projects.is_empty())
                    .dropdown_caret(true)
                    .dropdown_menu(move |menu, _, _| {
                        projects.iter().fold(menu, |menu, (id, name)| {
                            let (state, clicked) =
                                (project_state.clone(), id.clone());
                            menu.item(
                                PopupMenuItem::new(name.clone())
                                    .checked(project.as_ref() == Some(id))
                                    .on_click(move |_, _, cx| {
                                        state.update(cx, |state, cx| {
                                            state.select_run_project(
                                                clicked.clone(),
                                                cx,
                                            );
                                        });
                                    }),
                            )
                        })
                    }),
            )
            .child(
                Button::new("run-worktree")
                    .small()
                    .outline()
                    .icon(assets::IconName::GitBranch)
                    .label(worktree_name)
                    .tooltip("The folder that the workflow works in")
                    .dropdown_caret(true)
                    .dropdown_menu(move |menu, _, _| {
                        worktrees.iter().fold(menu, |menu, (id, name)| {
                            let (state, clicked) =
                                (worktree_state.clone(), id.clone());
                            menu.item(
                                PopupMenuItem::new(name.clone())
                                    .checked(*id == worktree)
                                    .on_click(move |_, _, cx| {
                                        state.update(cx, |state, cx| {
                                            state.select_run_worktree(
                                                clicked.clone(),
                                                cx,
                                            );
                                        });
                                    }),
                            )
                        })
                    }),
            )
    }

    /// The state of the whole run, the finished steps, the time, the price, and at the end the
    /// result or the error.
    fn summary(&self, run: &Run, cx: &Context<Self>) -> impl IntoElement + use<> {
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

    /// The runs of this workflow over the selected project, the archived ones too.
    fn history(
        &self,
        workflow: &Workflow,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.state.read(cx);
        let runs: Vec<_> = state
            .runs_of(state.run_project.as_ref()?)
            .into_iter()
            .filter(|run| run.workflow.id == workflow.id)
            .collect();
        if runs.is_empty() {
            return None;
        }

        let rows = runs.into_iter().map(|run| {
            let (state_entity, id) = (self.state.clone(), run.id.clone());
            let is_open = state.run.as_ref() == Some(&run.id);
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
        let retry = |slot: Slot| {
            let state = self.state.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                state.update(cx, |state, cx| state.retry(slot, cx));
            }
        };

        let workflow = self
            .workflow
            .as_ref()
            .and_then(|id| state.find_workflow(id))
            .cloned();
        let Some(workflow) = workflow else {
            return page.child(match &state.workflows {
                Loadable::Failed(error) => {
                    failed("retry-workflows", error, retry(Slot::Workflows))
                }
                Loadable::Loading => loading(cx),
                Loadable::Ready(_) => message("The workflow does not exist.", cx),
            });
        };
        let run = state.run.as_ref().and_then(|id| state.find_run(id));
        let run = run.filter(|run| run.workflow.id == workflow.id);
        let has_no_project =
            state.run_project.is_none() && state.projects.ready().is_some();

        page.child(
            v_flex()
                .w_full()
                .gap_4()
                .child(self.header(&workflow, run, cx))
                .child(self.target(cx))
                .when(has_no_project, |this| {
                    this.child(message(
                        "A workflow runs over a project. Create one in the sidebar first.",
                        cx,
                    ))
                })
                .children(
                    state
                        .runs
                        .error()
                        .map(|error| failed("retry-runs", error, retry(Slot::Runs))),
                )
                .children(run.map(|run| self.summary(run, cx)))
                .child(self.graph(&workflow, run, cx))
                .children(run.map(|run| self.observatory(run, cx)))
                .children(self.history(&workflow, cx)),
        )
    }
}
