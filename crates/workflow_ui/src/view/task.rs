//! A task with its runs.

use bridge::workflow::{PreparationState, RunState, Task};
use command::InternalCommand;
use floem::{
    AnyView, IntoView, ParentView, View,
    accesskit::Role,
    reactive::{Memo, SignalGet, SignalWith},
    style::CursorStyle,
    views::{Button, Decorators, Label, Stack, Svg},
};
use settings::{color::LapceColor, icon::LapceIcons};
use ui::{focus_target::navigable, keyed_stack::keyed_stack, widgets::Does};

use super::{
    parts::{
        Emphasis, button_row, confirm, dim, error, more_button, outcome_line,
        state_color, text_button, text_link,
    },
    run::{RunPlace, run_view},
    start::start_form,
};
use crate::{format, model::Place, panel::WorkflowsPanel};

pub(super) fn task_view(panel: &WorkflowsPanel, key: &str) -> impl View + use<> {
    let workflows = panel.workflows.clone();
    let config = panel.common.config;
    let task = {
        let (workflows, key) = (workflows.clone(), key.to_string());
        Memo::new(move |_| workflows.task(&key))
    };
    let is_open = {
        let (open, key) = (workflows.open_tasks, key.to_string());
        Memo::new(move |_| open.with(|open| open.contains(&key)))
    };
    let head = {
        let panel = panel.clone();
        Stack::new()
            .children_from(
                move || task.get(),
                move |task| {
                    task.map(|task| task_head(&panel, &task, is_open))
                        .into_iter()
                        .collect::<Vec<AnyView>>()
                },
            )
            .style(|s| s.width_full().min_width(0.0))
    };
    let actions = {
        let panel = panel.clone();
        Stack::new()
            .children_from(
                move || is_open.get().then(|| task.get()).flatten(),
                move |task| {
                    task.map(|task| task_actions(&panel, &task))
                        .into_iter()
                        .collect::<Vec<AnyView>>()
                },
            )
            .style(move |s| {
                s.width_full()
                    .min_width(0.0)
                    .apply_if(!is_open.get(), |s| s.hide())
            })
    };
    let form = start_form(panel, key);
    let runs = {
        let (panel, key) = (panel.clone(), key.to_string());
        Stack::new()
            .children_from(
                move || is_open.get(),
                move |is_open| {
                    is_open
                        .then(|| task_runs(&panel, &key))
                        .into_iter()
                        .collect::<Vec<AnyView>>()
                },
            )
            .style(move |s| {
                s.width_full()
                    .min_width(0.0)
                    .apply_if(!is_open.get(), |s| s.hide())
            })
    };
    Stack::new()
        .children((
            head,
            outcome_line(&workflows, Place::Task(key.to_string()), config),
            actions,
            form,
            runs,
        ))
        .accessible_role(Role::Group)
        .accessible_label(format!("Task {key}"))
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

fn task_head(panel: &WorkflowsPanel, task: &Task, is_open: Memo<bool>) -> AnyView {
    let workflows = &panel.workflows;
    let config = panel.common.config;
    let arrow = {
        let (workflows, key) = (workflows.clone(), task.key.clone());
        let icon = Svg::new(move || {
            config.get().ui_svg(if is_open.get() {
                LapceIcons::ITEM_OPENED
            } else {
                LapceIcons::ITEM_CLOSED
            })
        })
        .style(move |s| {
            let config = config.get();
            let size = config.ui.icon_size() as f32;
            s.size(size, size)
                .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
        });
        Button::new()
            .children(icon)
            .accessible_label(format!("Runs of {}", task.key))
            .does(
                {
                    let key = task.key.clone();
                    move || {
                        let is_open = is_open.get_untracked();
                        let does = if is_open { "Hide" } else { "Show" };
                        format!("{does} the runs of {key}")
                    }
                },
                config,
            )
            .on_click(move |_| workflows.toggle_task(&key))
            .semantics(move |node| node.set_expanded(is_open.get()))
            .style(move |s| {
                let config = config.get();
                let hovered = config.color(LapceColor::PANEL_HOVERED_BACKGROUND);
                navigable(s, &config)
                    .flex_shrink(0.0f32)
                    .padding(2.0)
                    .border(0.0)
                    .border_radius(4.0)
                    .background(floem::peniko::Color::TRANSPARENT)
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| s.background(hovered))
            })
    };
    let open = {
        let (workflows, route) = (workflows.clone(), task.route.clone());
        let place = Place::Task(task.key.clone());
        text_link(
            format!("{} {}", task.key, task.title),
            &format!("Open {}", task.key),
            config,
            move || workflows.open_page(&route, &place),
        )
    };
    let title = Stack::new()
        .children((arrow, open))
        .style(|s| s.width_full().min_width(0.0).gap(4.0).items_start());

    let state = |text: &'static str, color: &'static str| {
        Label::new(text)
            .style(move |s| s.color(config.get().color(color)).selectable(false))
            .into_any()
    };
    let preparation = task.preparation.state;
    let mut states = vec![state(
        format::preparation(preparation),
        match preparation {
            PreparationState::None => LapceColor::EDITOR_DIM,
            PreparationState::Running => state_color(RunState::Running),
            PreparationState::Ready => state_color(RunState::Done),
            PreparationState::Failed => state_color(RunState::Failed),
        },
    )];
    if let Some(merge_request) = &task.merge_request {
        let text = format::merge_request(merge_request.state);
        states.push(state(text, LapceColor::EDITOR_DIM));
    }
    let runs = {
        let (workflows, key) = (workflows.clone(), task.key.clone());
        // The last of each workflow, while it stands in the way of a new one.
        Memo::new(move |_| {
            let mut last: Vec<(String, RunState)> = Vec::new();
            for id in workflows
                .known_runs(|run| run.task == key && run.archived_at.is_none())
            {
                if let Some(run) = workflows.run(&id) {
                    let name = workflows.workflow_name(&run.workflow);
                    if last.iter().all(|(known, _)| *known != name) {
                        last.push((name, run.state));
                    }
                }
            }
            last
        })
    };
    let runs = Stack::new()
        .children_from(
            move || runs.get(),
            move |runs| {
                runs.into_iter()
                    .map(|(workflow, state)| {
                        let text =
                            format!("{workflow} {}", format::run_state(state));
                        Label::new(text).style(move |s| {
                            s.color(config.get().color(state_color(state)))
                                .selectable(false)
                        })
                    })
                    .collect::<Vec<_>>()
            },
        )
        .style(|s| s.gap(8.0));
    states.push(runs.into_any());
    let states = Stack::new().children(states).style(|s| {
        s.width_full()
            .min_width(0.0)
            .padding_left(22.0)
            .gap(8.0)
            .flex_wrap(floem::taffy::FlexWrap::Wrap)
    });
    let mut views = vec![title.into_any(), states.into_any()];
    // Also without a failure: a preparation can be too old.
    if let Some(message) = &task.preparation.error {
        let message = message.clone();
        let line = if preparation == PreparationState::Failed {
            error(message, config)
        } else {
            dim(message, config)
        };
        views.push(line.into_any());
    }
    Stack::new()
        .children(views)
        .style(|s| s.width_full().min_width(0.0).flex_col().gap(2.0))
        .into_any()
}

fn task_actions(panel: &WorkflowsPanel, task: &Task) -> AnyView {
    let workflows = &panel.workflows;
    let common = &panel.common;
    let config = common.config;
    let key = &task.key;
    let is_busy = {
        let (workflows, place) = (workflows.clone(), Place::Task(key.clone()));
        Memo::new(move |_| {
            workflows
                .outcome(&place)
                .is_some_and(|outcome| outcome.is_busy())
        })
    };
    let is_preparing = task.preparation.state == PreparationState::Running;
    let start = {
        let (workflows, key) = (workflows.clone(), key.clone());
        text_button(
            "Start\u{2026}",
            &format!("Start a workflow for {key}"),
            Emphasis::Primary,
            || false,
            config,
            move || workflows.toggle_form(&key),
        )
    };
    let prepare = {
        let (workflows, key) = (workflows.clone(), key.clone());
        text_button(
            "Prepare",
            &format!("Prepare {key}"),
            Emphasis::Plain,
            move || is_preparing || is_busy.get(),
            config,
            move || workflows.prepare(&key),
        )
    };
    let mut buttons = vec![start.into_any(), prepare.into_any()];
    let web = |text: &'static str, url: &str| {
        let (internal_command, uri) = (common.internal_command, url.to_string());
        text_button(
            text,
            &format!("{text} of {key}"),
            Emphasis::Plain,
            || false,
            config,
            move || {
                internal_command
                    .send(InternalCommand::OpenWebUri { uri: uri.clone() })
            },
        )
        .into_any()
    };
    if let Some(url) = &task.url {
        buttons.push(web("Task on the Web", url));
    }
    if let Some(merge_request) = &task.merge_request {
        buttons.push(web("Merge Request", &merge_request.url));
    }
    let archive = {
        let (panel, key) = (panel.clone(), key.clone());
        text_button(
            "Archive Task",
            &format!("Archive task {key}"),
            Emphasis::Plain,
            move || is_busy.get(),
            config,
            move || {
                let (workflows, task) = (panel.workflows.clone(), key.clone());
                confirm(
                    &panel.common,
                    format!("Archive {key}?"),
                    "The task leaves the board for good and is then only in the Archive.",
                    "Archive the Task",
                    move || workflows.archive_task(&task),
                );
            },
        )
    };
    buttons.push(archive.into_any());
    button_row().children(buttons).into_any()
}

fn task_runs(panel: &WorkflowsPanel, key: &str) -> AnyView {
    let config = panel.common.config;
    let task = Some(key.to_string());
    let list = {
        let (workflows, task) = (panel.workflows.clone(), task.clone());
        Memo::new(move |_| workflows.run_list(&task))
    };
    let notice = Memo::new(move |_| {
        list.with(|list| match &list.error {
            Some(message) => Some((message.clone(), true)),
            None if !list.is_ready => {
                Some(("Loading the runs\u{2026}".to_string(), false))
            }
            None if list.runs.is_empty() => {
                Some(("Nothing has run for this task.".to_string(), false))
            }
            None => None,
        })
    });
    let notice = Stack::new().children_from(
        move || notice.get(),
        move |notice| {
            notice
                .map(|(text, has_failed)| {
                    if has_failed {
                        error(text, config)
                    } else {
                        dim(text, config)
                    }
                })
                .into_iter()
                .collect::<Vec<_>>()
        },
    );
    let row = {
        let panel = panel.clone();
        move |id: String| run_view(&panel, &id, RunPlace::Task)
    };
    let older = {
        let workflows = panel.workflows.clone();
        move || workflows.load_older_runs(task.clone())
    };
    Stack::new()
        .children((
            notice,
            keyed_stack(
                move || list.with(|list| list.runs.clone()),
                |id| id.clone(),
                row,
            )
            .style(|s| s.width_full().flex_col()),
            more_button(
                || "Show Older Runs".to_string(),
                move || list.with(|list| list.next.is_some()),
                move || list.with(|list| list.is_loading),
                config,
                older,
            ),
        ))
        .style(|s| s.width_full().min_width(0.0).flex_col())
        .into_any()
}
