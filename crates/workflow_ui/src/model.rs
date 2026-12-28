//! What the panel knows, and its requests to the bridge. No views.

mod drafts;
mod runs;
#[cfg(test)]
mod tests;

use std::{cell::Cell, fmt, rc::Rc};

use bridge::{
    Method, RpcError,
    workflow::{
        ArchiveTask, Board, BoardAction, Connection, Draft, List, PreparationState,
        Prepare, Run, RunState, Start, Step, Task, TaskChanged, TaskView, Tasks,
        Workflow,
    },
};
use chrono::{DateTime, Utc};
use floem::reactive::{
    RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith,
};
use serde::Deserialize;

use crate::host::Host;

/// The service of the bridge.
const SERVICE: &str = "workflow";
/// The code of the answer when the state does not allow what was asked.
const NOT_ALLOWED_NOW: i64 = -32002;
/// How many tasks are shown before the user asks for more.
pub(crate) const TASKS_SHOWN: usize = 100;

/// What the panel lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    Tasks(TaskView),
    /// All runs.
    History,
}

/// Whether there are workflows to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Service {
    /// The panel has not been shown yet.
    NotAsked,
    Asking,
    /// The settings name no program for the bridge.
    NotSetUp,
    /// The bridge runs and has no workflows for this project.
    NotOffered,
    /// The bridge could not be started or has ended; the text says why.
    Failed(String),
    Ready,
}

/// Where the user did something. What came of it is shown there.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Place {
    Board,
    Task(String),
    /// The choice of what to start for a task.
    Start(String),
    Run(String),
    /// The drafts of a run.
    Drafts(String),
    /// A draft of a run.
    Draft(String, String),
}

/// What came of what the user did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// It goes on; the text says what.
    Busy(String),
    Failed(String),
    Done(String),
}

impl Outcome {
    pub(crate) fn is_busy(&self) -> bool {
        matches!(self, Self::Busy(_))
    }
}

/// Something that is read from the bridge.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Loaded<T> {
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Loaded<T> {
    pub(crate) fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            Self::Loading | Self::Failed(_) => None,
        }
    }
}

/// Runs as they are read by pages, the newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RunList {
    /// Their ids.
    pub(crate) runs: im::Vector<String>,
    /// Where the older ones start.
    pub(crate) next: Option<String>,
    pub(crate) is_loading: bool,
    /// At least one page was read.
    pub(crate) is_ready: bool,
    pub(crate) error: Option<String>,
}

/// What the user has chosen to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StartForm {
    pub(crate) task: String,
    /// The id of the workflow.
    pub(crate) workflow: Option<String>,
    /// `None` leaves it to the steps of the workflow, as with the effort.
    pub(crate) model: Option<&'static str>,
    pub(crate) effort: Option<&'static str>,
}

/// The state of the Workflows panel.
#[derive(Clone)]
pub struct Workflows {
    host: Rc<dyn Host>,
    clock: Rc<dyn Fn() -> DateTime<Utc>>,
    pub(crate) service: RwSignal<Service>,
    /// What is wrong while the bridge has no connection to the server of Builders.
    pub(crate) lost: RwSignal<Option<String>>,
    pub(crate) shown: RwSignal<Shown>,
    pub(crate) filter: RwSignal<String>,
    /// How many tasks are shown at most.
    pub(crate) limit: RwSignal<usize>,
    pub(crate) tasks: RwSignal<Loaded<Rc<Vec<Task>>>>,
    /// The number of the last request for tasks; the answers to those before are too late.
    tasks_asked: Rc<Cell<u64>>,
    pub(crate) workflows: RwSignal<Vec<Workflow>>,
    /// All runs that are known, by their ids.
    pub(crate) runs: RwSignal<im::HashMap<String, Run>>,
    /// The runs of a task by its key, and those of all tasks under `None`.
    pub(crate) lists: RwSignal<im::HashMap<Option<String>, RunList>>,
    /// The steps of the runs that show them, by the id of the run.
    pub(crate) steps: RwSignal<im::HashMap<String, Loaded<Vec<Step>>>>,
    pub(crate) open_tasks: RwSignal<im::HashSet<String>>,
    pub(crate) open_runs: RwSignal<im::HashSet<String>>,
    /// The drafts of the runs that show them, by the id of the run.
    pub(crate) drafts: RwSignal<im::HashMap<String, Loaded<Vec<Draft>>>>,
    /// The run and the draft whose text is edited.
    pub(crate) editing: RwSignal<Option<(String, String)>>,
    pub(crate) form: RwSignal<Option<StartForm>>,
    pub(crate) outcomes: RwSignal<im::HashMap<Place, Outcome>>,
    /// The time that running things are measured to.
    pub(crate) now: RwSignal<DateTime<Utc>>,
}

impl fmt::Debug for Workflows {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Workflows").finish_non_exhaustive()
    }
}

impl Workflows {
    pub fn new(cx: Scope, host: Rc<dyn Host>) -> Self {
        Self::with_clock(cx, host, Rc::new(Utc::now))
    }

    fn with_clock(
        cx: Scope,
        host: Rc<dyn Host>,
        clock: Rc<dyn Fn() -> DateTime<Utc>>,
    ) -> Self {
        Self {
            service: cx.create_rw_signal(Service::NotAsked),
            lost: cx.create_rw_signal(None),
            shown: cx.create_rw_signal(Shown::Tasks(TaskView::Current)),
            filter: cx.create_rw_signal(String::new()),
            limit: cx.create_rw_signal(TASKS_SHOWN),
            tasks: cx.create_rw_signal(Loaded::Loading),
            tasks_asked: Rc::default(),
            workflows: cx.create_rw_signal(Vec::new()),
            runs: cx.create_rw_signal(im::HashMap::new()),
            lists: cx.create_rw_signal(im::HashMap::new()),
            steps: cx.create_rw_signal(im::HashMap::new()),
            open_tasks: cx.create_rw_signal(im::HashSet::new()),
            open_runs: cx.create_rw_signal(im::HashSet::new()),
            drafts: cx.create_rw_signal(im::HashMap::new()),
            editing: cx.create_rw_signal(None),
            form: cx.create_rw_signal(None),
            outcomes: cx.create_rw_signal(im::HashMap::new()),
            now: cx.create_rw_signal(clock()),
            host,
            clock,
        }
    }

    /// Sends a request and calls `done` with the answer.
    fn ask<M: Method>(
        &self,
        params: &M,
        done: impl FnOnce(Result<M::Result, RpcError>) + 'static,
    ) {
        let params = match serde_json::to_value(params) {
            Ok(params) => params,
            Err(err) => {
                tracing::error!("workflows: `{}` cannot be sent: {err}", M::NAME);
                return done(Err(RpcError::new(
                    RpcError::INVALID_MESSAGE,
                    err.to_string(),
                )));
            }
        };
        let done = move |answer: Result<serde_json::Value, RpcError>| {
            done(answer.and_then(|value| {
                M::Result::deserialize(&value).map_err(|err| {
                    tracing::warn!("workflows: the answer to `{}`: {err}", M::NAME);
                    RpcError::new(
                        RpcError::INVALID_MESSAGE,
                        format!("unexpected answer to `{}`: {err}", M::NAME),
                    )
                })
            }))
        };
        self.host.request(M::NAME, params, Box::new(done));
    }

    /// Sends a request the user asked for at `place`, which says `busy` until the answer. An
    /// error is shown there; `done` gets the rest.
    fn act<M: Method>(
        &self,
        place: Place,
        busy: &str,
        params: &M,
        done: impl FnOnce(&Self, Result<M::Result, RpcError>) + 'static,
    ) {
        if self.is_busy(&place) {
            return;
        }
        self.tell(&place, Outcome::Busy(busy.to_string()));
        let this = self.clone();
        self.ask(params, move |answer| {
            match &answer {
                Ok(_) => this.forget(&place),
                Err(err) => this.tell(&place, Outcome::Failed(err.message.clone())),
            }
            done(&this, answer);
        });
    }

    fn tell(&self, place: &Place, outcome: Outcome) {
        self.outcomes.update(|outcomes| {
            outcomes.insert(place.clone(), outcome);
        });
    }

    fn forget(&self, place: &Place) {
        if self
            .outcomes
            .with_untracked(|outcomes| outcomes.contains_key(place))
        {
            self.outcomes.update(|outcomes| {
                outcomes.remove(place);
            });
        }
    }

    /// Whether what the user did at `place` goes on, untracked.
    fn is_busy(&self, place: &Place) -> bool {
        self.outcomes.with_untracked(|outcomes| {
            outcomes.get(place).is_some_and(Outcome::is_busy)
        })
    }

    /// What came of what the user did at `place`. Tracked.
    pub(crate) fn outcome(&self, place: &Place) -> Option<Outcome> {
        self.outcomes.with(|outcomes| outcomes.get(place).cloned())
    }

    /// The panel shows: asks the bridge whether it has workflows, unless it is known. Tracks the
    /// settings of the bridge.
    pub fn open(&self) {
        let is_set_up = self.host.is_set_up();
        match self.service.get_untracked() {
            Service::NotAsked | Service::NotSetUp => self.connect(is_set_up),
            Service::Asking
            | Service::NotOffered
            | Service::Failed(_)
            | Service::Ready => {}
        }
    }

    /// Whether there can be workflows here, as far as is known. Tracked.
    pub fn may_be_offered(&self) -> bool {
        self.host.is_set_up() && self.service.get() != Service::NotOffered
    }

    /// Asks the bridge again after it has failed.
    pub(crate) fn retry(&self) {
        self.connect(self.host.is_set_up());
    }

    fn connect(&self, is_set_up: bool) {
        if !is_set_up {
            self.service.set(Service::NotSetUp);
            return;
        }
        self.service.set(Service::Asking);
        let this = self.clone();
        self.host
            .introduce(Box::new(move |services| match services {
                Ok(services)
                    if services.iter().any(|service| service == SERVICE) =>
                {
                    this.service.set(Service::Ready);
                    this.reload();
                }
                Ok(_) => this.service.set(Service::NotOffered),
                Err(err) => this.service.set(Service::Failed(err.message)),
            }));
    }

    /// The bridge has ended without being asked to.
    pub fn bridge_ended(&self, message: &str) {
        self.lost.set(None);
        if self.service.get_untracked() != Service::NotAsked {
            self.service.set(Service::Failed(message.to_string()));
        }
    }

    /// Reads everything that is shown anew.
    pub(crate) fn reload(&self) {
        self.load_workflows();
        self.load_tasks();
        self.reload_runs();
        self.reload_drafts();
    }

    /// The bridge has connected to the server of Builders, or has lost it.
    pub fn connection_changed(&self, connection: &Connection) {
        if connection.connected {
            let was_lost = self.lost.with_untracked(Option::is_some);
            if was_lost {
                self.lost.set(None);
            }
            let has_failed = self
                .tasks
                .with_untracked(|tasks| matches!(tasks, Loaded::Failed(_)));
            // What was missed is not told again.
            if (was_lost || has_failed)
                && self.service.get_untracked() == Service::Ready
            {
                self.reload();
            }
        } else {
            let message = connection.message.clone().unwrap_or_default();
            self.lost.set(Some(message));
        }
    }

    fn load_workflows(&self) {
        let workflows = self.workflows;
        self.ask(&List {}, move |answer| match answer {
            Ok(list) => workflows.set(list.workflows),
            // The tasks are asked for with it and show the same.
            Err(err) => tracing::debug!("workflows: no list: {}", err.message),
        });
    }

    /// Shows the tasks of a view of the board, or the history.
    pub(crate) fn show(&self, shown: Shown) {
        if self.shown.get_untracked() == shown {
            return;
        }
        self.shown.set(shown);
        self.limit.set(TASKS_SHOWN);
        match shown {
            Shown::Tasks(_) => {
                self.tasks.set(Loaded::Loading);
                self.load_tasks();
            }
            Shown::History => self.need_runs(None),
        }
    }

    /// Reads the tasks of the view. Those there are stay until the answer.
    pub(crate) fn load_tasks(&self) {
        let Shown::Tasks(view) = self.shown.get_untracked() else {
            return;
        };
        let number = self.tasks_asked.get() + 1;
        self.tasks_asked.set(number);
        if self.tasks.with_untracked(|tasks| tasks.ready().is_none()) {
            self.tasks.set(Loaded::Loading);
        }
        let this = self.clone();
        self.ask(&Tasks { view }, move |answer| {
            if this.tasks_asked.get() != number {
                return;
            }
            this.tick();
            this.tasks.set(match answer {
                Ok(list) => Loaded::Ready(Rc::new(list.tasks)),
                Err(err) => Loaded::Failed(err.message),
            });
        });
    }

    /// The task with `key`, when it is in the list. Tracked.
    pub(crate) fn task(&self, key: &str) -> Option<Task> {
        self.tasks.with(|tasks| {
            tasks.ready()?.iter().find(|task| task.key == key).cloned()
        })
    }

    /// [`Self::task`], untracked.
    fn task_now(&self, key: &str) -> Option<Task> {
        self.tasks.with_untracked(|tasks| {
            tasks.ready()?.iter().find(|task| task.key == key).cloned()
        })
    }

    pub fn task_changed(&self, changed: TaskChanged) {
        let task = changed.task;
        let known = self.task_now(&task.key);
        // Another state can put it in another view.
        if known.is_none_or(|known| known.state != task.state) {
            if self.service.get_untracked() == Service::Ready {
                self.load_tasks();
            }
            return;
        }
        self.tick();
        self.tasks.update(|tasks| {
            if let Loaded::Ready(tasks) = tasks
                && let Some(known) = Rc::make_mut(tasks)
                    .iter_mut()
                    .find(|known| known.key == task.key)
            {
                *known = task;
            }
        });
    }

    /// Shows or hides the runs and the actions of a task.
    pub(crate) fn toggle_task(&self, key: &str) {
        if self.open_tasks.with_untracked(|open| open.contains(key)) {
            self.open_tasks.update(|open| {
                open.remove(key);
            });
        } else {
            self.open_task(key);
        }
    }

    fn open_task(&self, key: &str) {
        self.open_tasks.update(|open| {
            open.insert(key.to_string());
        });
        self.need_runs(Some(key.to_string()));
    }

    pub(crate) fn sync_board(&self) {
        let params = Board {
            action: BoardAction::Sync,
        };
        self.act(
            Place::Board,
            "Syncing the board\u{2026}",
            &params,
            |this, _| {
                // A part of it can be read even when the whole has failed.
                this.load_tasks();
            },
        );
    }

    /// Checks out the merge request of a task. The answer comes when that has ended.
    pub(crate) fn prepare(&self, key: &str) {
        let place = Place::Task(key.to_string());
        let key = key.to_string();
        let params = Prepare { task: key.clone() };
        self.act(
            place.clone(),
            "Preparing\u{2026}",
            &params,
            move |this, answer| {
                // The task itself says why, once it is told that it has changed.
                let is_told = this.task_now(&key).is_some_and(|task| {
                    task.preparation.state == PreparationState::Failed
                        && task.preparation.error.is_some()
                });
                if answer.is_err() && is_told {
                    this.forget(&place);
                }
            },
        );
    }

    pub(crate) fn archive_task(&self, key: &str) {
        let place = Place::Task(key.to_string());
        let params = ArchiveTask {
            task: key.to_string(),
        };
        self.act(place, "Archiving\u{2026}", &params, |this, answer| {
            if answer.is_ok() {
                this.load_tasks();
            }
        });
    }

    /// Opens or closes the choice of what to start for a task.
    pub(crate) fn toggle_form(&self, key: &str) {
        self.forget(&Place::Start(key.to_string()));
        let is_open = self.form.with_untracked(|form| {
            form.as_ref().is_some_and(|form| form.task == key)
        });
        if is_open {
            self.form.set(None);
            return;
        }
        // The first that can be started now.
        let is_prepared = self
            .task_now(key)
            .is_some_and(|task| task.preparation.state == PreparationState::Ready);
        let workflow = self.workflows.with_untracked(|workflows| {
            workflows
                .iter()
                .find(|workflow| is_prepared || !workflow.needs_preparation)
                .map(|workflow| workflow.id.clone())
        });
        self.form.set(Some(StartForm {
            task: key.to_string(),
            workflow,
            model: None,
            effort: None,
        }));
    }

    /// The workflow with `id`. Tracked.
    pub(crate) fn workflow(&self, id: &str) -> Option<Workflow> {
        self.workflows.with(|workflows| {
            workflows.iter().find(|workflow| workflow.id == id).cloned()
        })
    }

    /// The name of a workflow, its id until it is known. Tracked.
    pub(crate) fn workflow_name(&self, id: &str) -> String {
        self.workflow(id)
            .map_or_else(|| id.to_string(), |workflow| workflow.name)
    }

    /// Starts what is chosen. The run is shown under its task then.
    pub(crate) fn start(&self, form: &StartForm) {
        let Some(workflow) = form.workflow.clone() else {
            return;
        };
        let key = form.task.clone();
        let params = Start {
            workflow,
            task: key.clone(),
            model: form.model.map(str::to_string),
            effort: form.effort.map(str::to_string),
        };
        let place = Place::Start(key.clone());
        self.act(place, "Starting\u{2026}", &params, move |this, answer| {
            let started = match answer {
                Ok(started) => started,
                Err(err) if err.code == NOT_ALLOWED_NOW => {
                    let place = Place::Start(key);
                    return this.tell(&place, Outcome::Failed(why_not_now(&err)));
                }
                Err(_) => return,
            };
            let is_shown = this.form.with_untracked(|form| {
                form.as_ref().is_some_and(|form| form.task == key)
            });
            if is_shown {
                this.form.set(None);
            }
            this.take_run(started.run);
            this.open_task(&key);
        });
    }

    /// Opens a page. When it cannot be opened, `place` says why.
    pub(crate) fn open_page(&self, route: &str, place: &Place) {
        match self.host.open_page(route) {
            Ok(()) => {}
            Err(message) => self.tell(place, Outcome::Failed(message)),
        }
    }

    /// Whether something runs whose time is shown. Tracked.
    pub(crate) fn is_anything_running(&self) -> bool {
        self.runs
            .with(|runs| runs.values().any(|run| run.state == RunState::Running))
            || self.tasks.with(|tasks| {
                tasks.ready().is_some_and(|tasks| {
                    tasks.iter().any(|task| {
                        task.preparation.state == PreparationState::Running
                    })
                })
            })
    }

    /// Reads the clock.
    pub(crate) fn tick(&self) {
        self.now.set((self.clock)());
    }

    /// Tracks the time.
    pub(crate) fn track_time(&self) {
        self.now.track();
    }
}

/// Why a run cannot start now and what to do about it.
fn why_not_now(err: &RpcError) -> String {
    format!(
        "It cannot start now: {}. One run goes at a time, and a task has one run of each \
         workflow until that is archived.",
        err.message.trim_end_matches('.')
    )
}
