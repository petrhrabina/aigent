//! The choice of what to start for a task.

use bridge::workflow::PreparationState;
use floem::{
    AnyView, IntoView, ParentView, View,
    accesskit::Role,
    reactive::{Memo, RwSignal, SignalGet, SignalUpdate, SignalWith},
    views::{Decorators, Stack},
};
use settings::color::LapceColor;
use ui::keyed_stack::keyed_stack;

use super::parts::{
    Config, Emphasis, button_row, choice, confirm, dim, outcome_line, text_button,
};
use crate::{
    model::{Place, StartForm},
    panel::WorkflowsPanel,
};

/// What the agents of a run can use instead of what the workflow gives them. `None` leaves it
/// to the workflow. The protocol has the same values.
const MODELS: [(&str, Option<&str>); 4] = [
    ("Default", None),
    ("Haiku", Some("haiku")),
    ("Sonnet", Some("sonnet")),
    ("Opus", Some("opus")),
];
const EFFORTS: [(&str, Option<&str>); 6] = [
    ("Default", None),
    ("Low", Some("low")),
    ("Medium", Some("medium")),
    ("High", Some("high")),
    ("Extra high", Some("xhigh")),
    ("Max", Some("max")),
];

/// The form under the task with `key`, which is empty until the user opens it.
pub(super) fn start_form(panel: &WorkflowsPanel, key: &str) -> impl View + use<> {
    let form = panel.workflows.form;
    let is_open = {
        let key = key.to_string();
        Memo::new(move |_| {
            form.with(|form| form.as_ref().is_some_and(|form| form.task == key))
        })
    };
    let (panel, key) = (panel.clone(), key.to_string());
    Stack::new()
        .children_from(
            move || is_open.get(),
            move |is_open| {
                is_open
                    .then(|| open_form(&panel, &key))
                    .into_iter()
                    .collect::<Vec<AnyView>>()
            },
        )
        .style(move |s| {
            s.width_full()
                .min_width(0.0)
                .apply_if(!is_open.get(), |s| s.hide())
        })
}

fn open_form(panel: &WorkflowsPanel, key: &str) -> AnyView {
    let workflows = panel.workflows.clone();
    let config = panel.common.config;
    let form = workflows.form;

    let listed = workflows.workflows;
    let kinds = keyed_stack(
        move || listed.get(),
        |workflow| (workflow.id.clone(), workflow.name.clone()),
        move |workflow| {
            let (id, chosen) = (workflow.id.clone(), workflow.id);
            let name = format!("Workflow {}", workflow.name);
            let is_chosen = move || {
                form.with(|form| {
                    form.as_ref()
                        .is_some_and(|form| form.workflow.as_ref() == Some(&chosen))
                })
            };
            choice(
                workflow.name,
                &name,
                "Choose this workflow",
                is_chosen,
                config,
                move || {
                    change(form, |form| form.workflow = Some(id.clone()));
                },
            )
        },
    )
    .style(|s| s.flex_wrap(floem::taffy::FlexWrap::Wrap).gap(4.0));

    // The workflow that is chosen needs a preparation there is not.
    let is_unprepared = {
        let (workflows, key) = (workflows.clone(), key.to_string());
        Memo::new(move |_| {
            let id = form.with(|form| form.as_ref()?.workflow.clone());
            let needs = id
                .and_then(|id| workflows.workflow(&id))
                .is_some_and(|workflow| workflow.needs_preparation);
            needs
                && workflows.task(&key).is_some_and(|task| {
                    task.preparation.state != PreparationState::Ready
                })
        })
    };
    let hint = dim(
        "This workflow works on the checked out merge request: prepare the task first."
            .to_string(),
        config,
    )
    .style(move |s| s.apply_if(!is_unprepared.get(), |s| s.hide()));

    let place = Place::Start(key.to_string());
    let is_busy = {
        let (workflows, place) = (workflows.clone(), place.clone());
        Memo::new(move |_| {
            workflows
                .outcome(&place)
                .is_some_and(|outcome| outcome.is_busy())
        })
    };
    let start = {
        let panel = panel.clone();
        text_button(
            "Start",
            "Start the workflow",
            Emphasis::Primary,
            move || {
                is_busy.get()
                    || is_unprepared.get()
                    || form.with(|form| {
                        form.as_ref().is_none_or(|form| form.workflow.is_none())
                    })
            },
            config,
            move || ask_to_start(&panel),
        )
    };
    let close = {
        let (workflows, key) = (workflows.clone(), key.to_string());
        text_button(
            "Close",
            "Close the choice",
            Emphasis::Plain,
            move || is_busy.get(),
            config,
            move || workflows.toggle_form(&key),
        )
    };
    let models = MODELS.map(|(name, model)| {
        choice(
            name,
            &format!("Model {name}"),
            "Run it with this model",
            move || {
                form.with(|form| form.as_ref().is_some_and(|f| f.model == model))
            },
            config,
            move || change(form, |form| form.model = model),
        )
    });
    let efforts = EFFORTS.map(|(name, effort)| {
        choice(
            name,
            &format!("Effort {name}"),
            "Run it with this effort",
            move || {
                form.with(|form| form.as_ref().is_some_and(|f| f.effort == effort))
            },
            config,
            move || change(form, |form| form.effort = effort),
        )
    });
    Stack::new()
        .children((
            labelled("Workflow", kinds, config),
            labelled("Model", button_row().children(models), config),
            labelled("Effort", button_row().children(efforts), config),
            hint,
            outcome_line(&workflows, place, config),
            button_row().children((start, close)),
        ))
        .accessible_role(Role::Group)
        .accessible_label(format!("Start for {key}"))
        .style(move |s| {
            let config = config.get();
            s.width_full()
                .min_width(0.0)
                .flex_col()
                .gap(6.0)
                .padding(8.0)
                .border(1.0)
                .border_radius(6.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .background(config.color(LapceColor::EDITOR_BACKGROUND))
        })
        .into_any()
}

fn labelled(
    name: &'static str,
    values: impl View + 'static,
    config: Config,
) -> impl View {
    Stack::new()
        .children((dim(name.to_string(), config), values))
        .style(|s| s.width_full().min_width(0.0).flex_col().gap(2.0))
}

fn change(form: RwSignal<Option<StartForm>>, change: impl FnOnce(&mut StartForm)) {
    form.update(|form| {
        if let Some(form) = form {
            change(form);
        }
    });
}

fn ask_to_start(panel: &WorkflowsPanel) {
    let workflows = panel.workflows.clone();
    let Some(form) = workflows.form.get_untracked() else {
        return;
    };
    let Some(id) = &form.workflow else {
        return;
    };
    let name = workflows.workflow_name(id);
    confirm(
        &panel.common,
        format!("Start {name} for {}?", form.task),
        "The run calls paid Claude models and costs money. It runs inside the server of \
         Builders, also when Aigent is closed. Only one run goes at a time.",
        "Start the Run",
        move || workflows.start(&form),
    );
}
