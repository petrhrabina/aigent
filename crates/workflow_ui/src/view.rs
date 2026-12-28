//! The view of the panel.

mod drafts;
mod editor_box;
mod parts;
mod run;
mod start;
mod task;

use std::{cell::RefCell, rc::Rc, time::Duration};

use bridge::workflow::{RunState, TaskView};
use editor::text_input::TextInputBuilder;
use floem::{
    AnyView, IntoView, ParentView, Timer, View,
    accesskit::Role,
    event::listener,
    kurbo::{Point, Size},
    reactive::{Effect, Memo, RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::{CursorStyle, CustomStylable, FlexDirection},
    taffy::Overflow,
    views::{Decorators, Empty, Label, Scroll, Stack},
};
use settings::color::LapceColor;
use ui::keyed_stack::keyed_stack;

use self::{
    parts::{
        Emphasis, choice, column, dim, more_button, outcome_line, text_button,
        wrapped,
    },
    run::{RunPlace, run_view},
    task::task_view,
};
use crate::{
    model::{Loaded, Place, Service, Shown, TASKS_SHOWN},
    panel::WorkflowsPanel,
    rows::{Row, run_matches, task_rows},
};

const VIEWS: [(&str, Shown); 4] = [
    ("Current", Shown::Tasks(TaskView::Current)),
    ("Backlog", Shown::Tasks(TaskView::Backlog)),
    ("Archive", Shown::Tasks(TaskView::Archive)),
    ("History", Shown::History),
];

/// The panel. The bridge is asked, which starts it, when the panel shows for the first time:
/// `is_shown`.
pub fn workflows_panel(
    panel: WorkflowsPanel,
    is_shown: impl Fn() -> bool + 'static,
) -> impl View {
    let is_shown = Memo::new(move |_| is_shown());
    {
        let workflows = panel.workflows.clone();
        Effect::new(move |_| {
            if is_shown.get() {
                workflows.open();
            }
        });
    }
    keep_time(&panel, is_shown);

    let service = panel.workflows.service;
    let is_ready = Memo::new(move |_| service.get() == Service::Ready);
    let content = {
        let panel = panel.clone();
        Stack::new()
            .children_from(
                move || is_ready.get(),
                move |is_ready| {
                    if is_ready {
                        lists(&panel).into_any()
                    } else {
                        service_notice(&panel).into_any()
                    }
                },
            )
            .style(|s| s.size_full().flex_col().min_height(0.0))
    };
    Stack::new()
        .children(content)
        .style(|s| s.absolute().size_full().flex_col().line_height(1.5))
        .debug_name("Workflows Panel")
}

/// Reads the clock each second while something runs and the panel shows it.
fn keep_time(panel: &WorkflowsPanel, is_shown: Memo<bool>) {
    let workflows = panel.workflows.clone();
    let is_running = {
        let workflows = workflows.clone();
        Memo::new(move |_| workflows.is_anything_running())
    };
    let timer: Rc<RefCell<Option<Timer>>> = Rc::default();
    Effect::new(move |_| {
        if let Some(timer) = timer.take() {
            timer.cancel();
        }
        if !is_shown.get() || !is_running.get() {
            return;
        }
        workflows.track_time();
        let workflows = workflows.clone();
        let next = Timer::after(Duration::from_secs(1), move || workflows.tick());
        *timer.borrow_mut() = Some(next);
    });
}

/// Why there are no workflows, and what to do about it.
fn service_notice(panel: &WorkflowsPanel) -> impl View + use<> {
    let config = panel.common.config;
    let service = panel.workflows.service;
    let workflows = panel.workflows.clone();
    column(12.0).children_from(
        move || service.get(),
        move |service| {
            let (title, advice, has_failed) = match service {
                Service::NotAsked | Service::Asking | Service::Ready => {
                    ("Asking the bridge\u{2026}", String::new(), false)
                }
                Service::NotSetUp => (
                    "The bridge is not set up",
                    "Workflows are run by the project Builders, which Aigent reaches \
                     through the bridge. Set its command in the settings, in [bridge]."
                        .to_string(),
                    false,
                ),
                Service::NotOffered => (
                    "This project has no workflows",
                    "They are offered in the folder of Builders, and in the repository \
                     they work on. The repository is known only when the server of \
                     Builders runs as the bridge starts: run `task start` in the folder \
                     of Builders and open the project again."
                        .to_string(),
                    false,
                ),
                Service::Failed(message) => {
                    ("The bridge does not run", message, true)
                }
            };
            let mut views = vec![Label::new(title).style(wrapped).into_any()];
            if !advice.is_empty() {
                views.push(dim(advice, config).into_any());
            }
            if has_failed {
                let workflows = workflows.clone();
                let retry = text_button(
                    "Try Again",
                    "Try Again",
                    Emphasis::Plain,
                    || false,
                    config,
                    move || workflows.retry(),
                );
                views.push(retry.into_any());
            }
            views
        },
    )
}

/// The header and what it switches between.
fn lists(panel: &WorkflowsPanel) -> impl View + use<> {
    let shown = panel.workflows.shown;
    let content = {
        let panel = panel.clone();
        Stack::new()
            .children_from(
                move || shown.get() == Shown::History,
                move |is_history| {
                    if is_history {
                        history(&panel).into_any()
                    } else {
                        tasks(&panel).into_any()
                    }
                },
            )
            .style(|s| s.width_full().flex_col().min_width(0.0))
    };
    let scroll = Scroll::new(
        Stack::new()
            .children((running(panel), content))
            .style(|s| s.width_full().flex_col().padding_bottom(12.0)),
    )
    .style(|s| s.absolute().size_full().overflow_x(Overflow::Hidden));
    Stack::new()
        .children((
            header(panel),
            lost_notice(panel),
            Stack::new().children(scroll).style(|s| {
                s.width_full()
                    .flex_grow(1.0f32)
                    .flex_basis(0.0)
                    .min_height(0.0)
            }),
        ))
        .style(|s| s.size_full().flex_col())
}

fn header(panel: &WorkflowsPanel) -> impl View + use<> {
    let workflows = panel.workflows.clone();
    let config = panel.common.config;
    let views = VIEWS.map(|(name, shown)| {
        let current = workflows.shown;
        let workflows = workflows.clone();
        choice(
            name,
            name,
            &format!("Show {}", name.to_lowercase()),
            move || current.get() == shown,
            config,
            move || workflows.show(shown),
        )
    });
    let sync = {
        let (busy, act) = (workflows.clone(), workflows.clone());
        text_button(
            "Sync",
            "Sync Board",
            Emphasis::Plain,
            move || busy.outcome(&Place::Board).is_some_and(|o| o.is_busy()),
            config,
            move || act.sync_board(),
        )
    };
    column(8.0)
        .children((
            Stack::new()
                .children((
                    Stack::new().children(views).style(|s| {
                        s.gap(4.0).flex_wrap(floem::taffy::FlexWrap::Wrap)
                    }),
                    Empty::new().style(|s| s.flex_grow(1.0f32)),
                    sync,
                ))
                .style(|s| {
                    s.width_full()
                        .gap(4.0)
                        .items_center()
                        .flex_wrap(floem::taffy::FlexWrap::Wrap)
                }),
            filter(panel),
            outcome_line(&workflows, Place::Board, config),
        ))
        .style(|s| s.padding_bottom(6.0))
}

fn filter(panel: &WorkflowsPanel) -> impl View + use<> {
    let config = panel.common.config;
    let cursor_x = RwSignal::new(0.0);
    let has_focus = panel.has_focus(false);
    let shown = panel.workflows.shown;
    let input = TextInputBuilder::new()
        .routed()
        .is_focused(move || has_focus(true))
        .build_editor(panel.filter.clone())
        .placeholder(move || {
            if shown.get() == Shown::History {
                "Filter runs".to_string()
            } else {
                "Filter tasks".to_string()
            }
        })
        .on_cursor_pos(move |point| cursor_x.set(point.x))
        .style(|s| s.padding_vert(4.0).padding_horiz(8.0).min_width_full());
    let panel = panel.clone();
    Scroll::new(input)
        .ensure_visible(move || {
            Size::new(20.0, 0.0)
                .to_rect()
                .with_origin(Point::new(cursor_x.get(), 0.0))
        })
        .on_event_cont(listener::PointerDown, move |_, _| panel.focus(false))
        .custom_style(|s| s.hide_bars(true))
        .style(move |s| {
            let config = config.get();
            s.width_full()
                .scrollbar_width(0.0)
                .cursor(CursorStyle::Text)
                .items_center()
                .background(config.color(LapceColor::EDITOR_BACKGROUND))
                .border(1.0)
                .border_radius(6.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
        })
}

/// What to do while there is no server. It goes away by itself.
fn lost_notice(panel: &WorkflowsPanel) -> impl View + use<> {
    let config = panel.common.config;
    let lost = panel.workflows.lost;
    column(4.0)
        .children((
            Label::new("The server of Builders does not answer").style(move |s| {
                wrapped(s).color(config.get().color(LapceColor::LAPCE_WARN))
            }),
            Label::new(move || lost.get().unwrap_or_default()).style(move |s| {
                wrapped(s)
                    .apply_if(lost.with(|lost| lost.as_deref() == Some("")), |s| {
                        s.hide()
                    })
            }),
            dim(
                "Run `task start` in the folder of Builders, or `task restart` when it \
                 runs an older version. The panel connects again by itself."
                    .to_string(),
                config,
            ),
        ))
        .semantics(|node| {
            node.set_role(Role::Alert);
            node.set_label("Connection lost");
        })
        .style(move |s| {
            let config = config.get();
            s.background(config.color(LapceColor::EDITOR_BACKGROUND))
                .border_top(1.0)
                .border_bottom(1.0)
                .border_color(config.color(LapceColor::LAPCE_BORDER))
                .apply_if(lost.with(Option::is_none), |s| s.hide())
        })
}

/// A heading over rows.
fn heading(text: impl Fn() -> String + 'static, panel: &WorkflowsPanel) -> Label {
    let config = panel.common.config;
    Label::new(text).style(move |s| {
        let config = config.get();
        s.width_full()
            .padding_horiz(10.0)
            .padding_vert(4.0)
            .color(config.color(LapceColor::EDITOR_DIM))
            .background(config.color(LapceColor::EDITOR_BACKGROUND))
            .selectable(false)
    })
}

/// The runs that go on, whatever the list under them shows.
fn running(panel: &WorkflowsPanel) -> impl View + use<> {
    let runs = {
        let workflows = panel.workflows.clone();
        Memo::new(move |_| {
            workflows.known_runs(|run| run.state == RunState::Running)
        })
    };
    let row = {
        let panel = panel.clone();
        move |id: String| run_view(&panel, &id, RunPlace::Running)
    };
    Stack::new()
        .children((
            heading(|| "Running now".to_string(), panel),
            keyed_stack(move || runs.get(), |id| id.clone(), row)
                .style(|s| s.width_full().flex_col()),
        ))
        .accessible_role(Role::Group)
        .accessible_label("Running now")
        .style(move |s| {
            s.width_full()
                .flex_direction(FlexDirection::Column)
                .apply_if(runs.with(Vec::is_empty), |s| s.hide())
        })
}

fn tasks(panel: &WorkflowsPanel) -> impl View + use<> {
    let config = panel.common.config;
    let workflows = &panel.workflows;
    let (tasks, filter, limit) =
        (workflows.tasks, workflows.filter, workflows.limit);
    let rows = Memo::new(move |_| {
        tasks.with(|tasks| match tasks.ready() {
            Some(tasks) => {
                filter.with(|filter| task_rows(tasks, filter, limit.get()))
            }
            None => (Vec::new(), 0),
        })
    });
    let notice = Memo::new(move |_| {
        tasks.with(|tasks| match tasks {
            Loaded::Loading => {
                Some(("Loading the tasks\u{2026}".to_string(), false))
            }
            Loaded::Failed(message) => Some((message.clone(), true)),
            Loaded::Ready(tasks) if tasks.is_empty() => {
                Some(("There are no tasks here.".to_string(), false))
            }
            Loaded::Ready(_) if rows.with(|(rows, _)| rows.is_empty()) => {
                Some(("No task matches the filter.".to_string(), false))
            }
            Loaded::Ready(_) => None,
        })
    });
    let reload = {
        let workflows = workflows.clone();
        move || workflows.reload()
    };
    let row = {
        let panel = panel.clone();
        move |row: Row| match row {
            Row::Group(state, count) => {
                heading(move || format!("{state} \u{b7} {count}"), &panel).into_any()
            }
            Row::Task(key) => task_view(&panel, &key).into_any(),
        }
    };
    Stack::new()
        .children((
            list_notice(notice, config, reload),
            keyed_stack(
                move || rows.with(|(rows, _)| rows.clone()),
                |row| row.clone(),
                row,
            )
            .style(|s| s.width_full().flex_col()),
            more_button(
                move || format!("Show More ({} left)", rows.with(|(_, left)| *left)),
                move || rows.with(|(_, left)| *left > 0),
                || false,
                config,
                move || limit.update(|limit| *limit += TASKS_SHOWN),
            ),
        ))
        .style(|s| s.width_full().flex_col())
}

/// Says why a list is empty. An error, which is `true` in `notice`, can be tried again.
fn list_notice(
    notice: Memo<Option<(String, bool)>>,
    config: parts::Config,
    retry: impl Fn() + Clone + 'static,
) -> impl View {
    column(8.0)
        .children_from(
            move || notice.get(),
            move |notice| {
                let mut views: Vec<AnyView> = Vec::new();
                if let Some((text, has_failed)) = notice {
                    views.push(dim(text, config).into_any());
                    if has_failed {
                        let button = text_button(
                            "Try Again",
                            "Try Again",
                            Emphasis::Plain,
                            || false,
                            config,
                            retry.clone(),
                        );
                        views.push(button.into_any());
                    }
                }
                views
            },
        )
        .style(move |s| s.apply_if(notice.with(Option::is_none), |s| s.hide()))
}

/// All runs, the archived ones too, by pages.
fn history(panel: &WorkflowsPanel) -> impl View + use<> {
    let config = panel.common.config;
    let list = {
        let workflows = panel.workflows.clone();
        Memo::new(move |_| workflows.run_list(&None))
    };
    let shown = {
        let workflows = panel.workflows.clone();
        Memo::new(move |_| {
            let filter = workflows.filter.get();
            list.with(|list| list.runs.clone())
                .into_iter()
                .filter(|id| {
                    workflows.run(id).is_some_and(|run| {
                        let title = workflows.task(&run.task).map(|task| task.title);
                        let workflow = workflows.workflow_name(&run.workflow);
                        run_matches(&run, &workflow, title.as_deref(), &filter)
                    })
                })
                .collect::<Vec<String>>()
        })
    };
    let notice = Memo::new(move |_| {
        list.with(|list| match &list.error {
            Some(message) => Some((message.clone(), true)),
            None if !list.is_ready => {
                Some(("Loading the runs\u{2026}".to_string(), false))
            }
            None if list.runs.is_empty() => {
                Some(("Nothing has run yet.".to_string(), false))
            }
            None if shown.with(Vec::is_empty) => Some((
                "No run that has been read matches the filter.".to_string(),
                false,
            )),
            None => None,
        })
    });
    let retry = {
        let workflows = panel.workflows.clone();
        move || workflows.reload()
    };
    let older = {
        let workflows = panel.workflows.clone();
        move || workflows.load_older_runs(None)
    };
    let row = {
        let panel = panel.clone();
        move |id: String| run_view(&panel, &id, RunPlace::History)
    };
    Stack::new()
        .children((
            list_notice(notice, config, retry),
            keyed_stack(move || shown.get(), |id| id.clone(), row)
                .style(|s| s.width_full().flex_col()),
            more_button(
                || "Show Older Runs".to_string(),
                move || list.with(|list| list.next.is_some()),
                move || list.with(|list| list.is_loading),
                config,
                older,
            ),
        ))
        .accessible_role(Role::Group)
        .accessible_label("History")
        .style(|s| s.width_full().flex_col())
}
