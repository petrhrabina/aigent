//! A run with its steps.

use bridge::workflow::{Run, RunState, Step};
use chrono::{DateTime, Utc};
use floem::{
    AnyView, IntoView, ParentView, View,
    accesskit::Role,
    reactive::{Memo, RwSignal, SignalGet, SignalWith},
    views::{Decorators, Empty, Label, Stack},
};
use settings::color::LapceColor;

use super::{
    drafts::drafts_view,
    parts::{
        Config, Emphasis, button_row, confirm, dim, error, outcome_line,
        state_color, text_button, text_link, wrapped,
    },
};
use crate::{
    format,
    model::{Loaded, Place, Workflows},
    panel::WorkflowsPanel,
};

/// Where a run is listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RunPlace {
    /// Among those that go on. Its steps are always shown.
    Running,
    /// Under its task.
    Task,
    History,
}

pub(super) fn run_view(
    panel: &WorkflowsPanel,
    id: &str,
    place: RunPlace,
) -> impl View + use<> {
    let workflows = panel.workflows.clone();
    let config = panel.common.config;
    let run = {
        let (workflows, id) = (workflows.clone(), id.to_string());
        Memo::new(move |_| workflows.run(&id))
    };
    let shows_steps = {
        let (open, id) = (workflows.open_runs, id.to_string());
        Memo::new(move |_| {
            place == RunPlace::Running || open.with(|open| open.contains(&id))
        })
    };
    let head = {
        let panel = panel.clone();
        Stack::new()
            .children_from(
                move || run.get(),
                move |run| {
                    run.map(|run| run_head(&panel, &run, place, shows_steps))
                        .into_iter()
                        .collect::<Vec<AnyView>>()
                },
            )
            .style(|s| s.width_full().min_width(0.0))
    };
    let steps = {
        let (workflows, id) = (workflows.clone(), id.to_string());
        Stack::new()
            .children_from(
                move || shows_steps.get(),
                move |shows| {
                    shows
                        .then(|| steps_view(&workflows, &id, config))
                        .into_iter()
                        .collect::<Vec<AnyView>>()
                },
            )
            .style(move |s| {
                s.width_full()
                    .min_width(0.0)
                    .apply_if(!shows_steps.get(), |s| s.hide())
            })
    };
    let has_drafts = {
        let (drafts, id) = (workflows.drafts, id.to_string());
        Memo::new(move |_| {
            place != RunPlace::Running
                && drafts.with(|drafts| drafts.contains_key(&id))
        })
    };
    let drafts = {
        let (panel, id) = (panel.clone(), id.to_string());
        Stack::new()
            .children_from(
                move || has_drafts.get(),
                move |has_drafts| {
                    has_drafts
                        .then(|| drafts_view(&panel, &id).into_any())
                        .into_iter()
                        .collect::<Vec<AnyView>>()
                },
            )
            .style(move |s| {
                s.width_full()
                    .min_width(0.0)
                    .apply_if(!has_drafts.get(), |s| s.hide())
            })
    };
    let name = {
        let workflows = workflows.clone();
        move || {
            run.get().map_or_else(String::new, |run| {
                let workflow = workflows.workflow_name(&run.workflow);
                format!("Run {workflow} of {}", run.task)
            })
        }
    };
    Stack::new()
        .children((
            head,
            outcome_line(&workflows, Place::Run(id.to_string()), config),
            steps,
            drafts,
        ))
        .semantics(move |node| {
            node.set_role(Role::Group);
            node.set_label(name());
        })
        .style(move |s| {
            s.width_full()
                .min_width(0.0)
                .flex_col()
                .gap(4.0)
                .padding_horiz(10.0)
                .padding_vert(6.0)
                .border_bottom(1.0)
                .border_color(config.get().color(LapceColor::LAPCE_BORDER))
        })
}

/// What a run is, and what can be done with it.
fn run_head(
    panel: &WorkflowsPanel,
    run: &Run,
    place: RunPlace,
    shows_steps: Memo<bool>,
) -> AnyView {
    let workflows = &panel.workflows;
    let config = panel.common.config;
    let workflow = workflows.workflow_name(&run.workflow);
    let title = if place == RunPlace::Task {
        workflow.clone()
    } else {
        format!("{workflow} \u{b7} {}", run.task)
    };
    let open = {
        let (workflows, route) = (workflows.clone(), run.route.clone());
        let place = Place::Run(run.id.clone());
        text_link(
            title,
            &format!("Open {workflow} of {}", run.task),
            config,
            move || workflows.open_page(&route, &place),
        )
    };
    let first = button_row().children((
        open,
        state_label(run.state, config),
        Empty::new().style(|s| s.flex_grow(1.0f32)),
        spent_label(
            // Without its end it is not known how long it took.
            is_measured(run.state, run.finished_at.as_deref())
                .then(|| run.started_at.clone()),
            run.finished_at.clone(),
            run.cost_usd,
            workflows.now,
            config,
        ),
    ));
    let mut when = format::moment(&run.started_at);
    if run.archived_at.is_some() {
        when.push_str(" \u{b7} archived");
    }
    let mut views = vec![first.into_any(), dim(when, config).into_any()];
    if let Some(message) = &run.error {
        views.push(error(message.clone(), config).into_any());
    }
    views.push(run_actions(panel, run, &workflow, place, shows_steps));
    Stack::new()
        .children(views)
        .style(|s| s.width_full().min_width(0.0).flex_col().gap(2.0))
        .into_any()
}

fn run_actions(
    panel: &WorkflowsPanel,
    run: &Run,
    workflow: &str,
    place: RunPlace,
    shows_steps: Memo<bool>,
) -> AnyView {
    let config = panel.common.config;
    let subject = format!("{workflow} of {}", run.task);
    let is_busy = {
        let (workflows, place) =
            (panel.workflows.clone(), Place::Run(run.id.clone()));
        let busy = Memo::new(move |_| {
            workflows
                .outcome(&place)
                .is_some_and(|outcome| outcome.is_busy())
        });
        move || busy.get()
    };
    let mut buttons: Vec<AnyView> = Vec::new();
    if place != RunPlace::Running {
        let (workflows, id) = (panel.workflows.clone(), run.id.clone());
        let text = move || {
            if shows_steps.get() {
                "Hide Steps".to_string()
            } else {
                "Steps".to_string()
            }
        };
        let button = text_button(
            text,
            &format!("Steps of {subject}"),
            Emphasis::Plain,
            || false,
            config,
            move || workflows.toggle_run(&id),
        );
        buttons.push(button.into_any());
    }
    if run.state == RunState::Running {
        let (panel, id) = (panel.clone(), run.id.clone());
        let title = format!("Stop {subject}?");
        let button = text_button(
            "Stop",
            &format!("Stop {subject}"),
            Emphasis::Plain,
            is_busy,
            config,
            move || {
                let (workflows, id) = (panel.workflows.clone(), id.clone());
                confirm(
                    &panel.common,
                    title.clone(),
                    "Its agents end and it cannot go on. What it has done can still be \
                     read.",
                    "Stop the Run",
                    move || workflows.cancel(&id),
                );
            },
        );
        buttons.push(button.into_any());
    } else {
        // Drafts are what a run wrote at its end.
        if run.state == RunState::Done {
            let (workflows, id) = (panel.workflows.clone(), run.id.clone());
            let button = text_button(
                "Drafts",
                &format!("Drafts of {subject}"),
                Emphasis::Plain,
                || false,
                config,
                move || workflows.toggle_drafts(&id),
            );
            buttons.push(button.into_any());
        }
        if run.archived_at.is_none() {
            let (workflows, id) = (panel.workflows.clone(), run.id.clone());
            let button = text_button(
                "Archive",
                &format!("Archive {subject}"),
                Emphasis::Plain,
                is_busy,
                config,
                move || workflows.archive_run(&id),
            );
            buttons.push(button.into_any());
        }
    }
    button_row()
        .children(buttons)
        .style(|s| s.padding_top(2.0))
        .into_any()
}

fn state_label(state: RunState, config: Config) -> impl View {
    Label::new(format::run_state(state)).style(move |s| {
        s.color(config.get().color(state_color(state)))
            .selectable(false)
    })
}

/// How long something took and what it cost. The time of what goes on follows the clock.
fn spent_label(
    started: Option<String>,
    finished: Option<String>,
    cost: Option<f64>,
    now: RwSignal<DateTime<Utc>>,
    config: Config,
) -> impl View {
    Label::new(move || {
        let time = started.as_ref().map(|started| {
            let now = if finished.is_some() {
                now.get_untracked()
            } else {
                now.get()
            };
            format::duration(started, finished.as_deref(), now)
        });
        let parts: Vec<String> =
            time.into_iter().chain(cost.map(format::cost)).collect();
        parts.join(" \u{b7} ")
    })
    .style(move |s| {
        s.color(config.get().color(LapceColor::EDITOR_DIM))
            .selectable(false)
    })
}

/// Whether it can be told how long something took.
fn is_measured(state: RunState, finished: Option<&str>) -> bool {
    finished.is_some() || state == RunState::Running
}

fn steps_view(workflows: &Workflows, id: &str, config: Config) -> AnyView {
    let now = workflows.now;
    let steps = {
        let (steps, id) = (workflows.steps, id.to_string());
        Memo::new(move |_| steps.with(|steps| steps.get(&id).cloned()))
    };
    Stack::new()
        .children_from(
            move || steps.get(),
            move |steps| match steps {
                None => Vec::new(),
                Some(Loaded::Loading) => {
                    vec![
                        dim("Loading the steps\u{2026}".to_string(), config)
                            .into_any(),
                    ]
                }
                Some(Loaded::Failed(message)) => {
                    vec![error(message, config).into_any()]
                }
                Some(Loaded::Ready(steps)) if steps.is_empty() => {
                    vec![dim("No step has begun.".to_string(), config).into_any()]
                }
                Some(Loaded::Ready(steps)) => steps
                    .iter()
                    .map(|step| step_view(step, now, config))
                    .collect::<Vec<AnyView>>(),
            },
        )
        .accessible_role(Role::List)
        .accessible_label("Steps")
        .style(move |s| {
            s.width_full()
                .min_width(0.0)
                .flex_col()
                .gap(2.0)
                .padding_left(8.0)
                .border_left(2.0)
                .border_color(config.get().color(LapceColor::LAPCE_BORDER))
        })
        .into_any()
}

fn step_view(step: &Step, now: RwSignal<DateTime<Utc>>, config: Config) -> AnyView {
    let name = step.name.clone();
    let described = format!("{}: {}", step.name, format::run_state(step.state));
    let is_measured = is_measured(step.state, step.finished_at.as_deref());
    let line = button_row().children((
        Label::new(name).style(wrapped),
        state_label(step.state, config),
        Empty::new().style(|s| s.flex_grow(1.0f32)),
        spent_label(
            step.started_at.clone().filter(|_| is_measured),
            step.finished_at.clone(),
            step.cost_usd,
            now,
            config,
        ),
    ));
    let mut views = vec![line.into_any()];
    if let Some(message) = &step.error {
        views.push(error(message.clone(), config).into_any());
    }
    Stack::new()
        .children(views)
        .accessible_role(Role::ListItem)
        .accessible_label(described)
        .style(|s| s.width_full().min_width(0.0).flex_col())
        .into_any()
}
