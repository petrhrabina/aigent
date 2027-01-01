//! One run, on a thread that starts the steps and waits for them.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
    time::SystemTime,
};

use fs::File;
use record::Owner;
use serde_json::{Map, Value};
use workspace::WorkspaceId;

use crate::{
    News, RunId, State,
    brick::{Plan, Work},
    check::Checked,
    definition::{RUN, StepDefinition},
    pages::Given,
    said::Said,
    shared::{INTERRUPTED, Shared, waiting},
    stop::Stop,
    table::StepRow,
};

/// How many steps of a run are carried out at the same time.
const AT_ONCE: usize = 4;

pub(crate) struct Running {
    pub(crate) shared: Arc<Shared>,
    pub(crate) id: RunId,
    pub(crate) workspace: WorkspaceId,
    pub(crate) cwd: PathBuf,
    /// An empty folder for the steps that do not work in `cwd`.
    pub(crate) empty: PathBuf,
    /// That of the run.
    pub(crate) folder: PathBuf,
    pub(crate) checked: Checked,
    pub(crate) input: Option<Value>,
    pub(crate) pages: Given,
    pub(crate) stop: Stop,
    /// Held until the end.
    pub(crate) lock: File,
}

/// How a step has ended.
struct Ended {
    index: usize,
    /// Can be there with an error too, such as one that does not fit its schema.
    output: Option<Value>,
    error: Option<String>,
    cost_usd: f64,
}

impl Running {
    /// Steps begin as soon as all those they wait for are done. After the first that fails, or after a
    /// stop, no other begins: a run cannot go on later, so it would be paid for in vain. Those that run
    /// already end by themselves after a failure, and are told to stop by a stop.
    pub(crate) fn go(self) {
        let steps = &self.checked.definition.steps;
        let mut rows: Vec<_> = steps.iter().map(waiting).collect();
        let mut goes_on = true;
        thread::scope(|scope| {
            let (sender, ended) = mpsc::channel();
            let mut running = 0;
            loop {
                while goes_on && !self.stop.is_stopped() && running < AT_ONCE {
                    let Some(index) = next(steps, &rows) else {
                        break;
                    };
                    let input = self.input_of(&steps[index], steps, &rows);
                    rows[index].state = State::Running;
                    rows[index].started = Some(SystemTime::now());
                    // What cannot be written down must not be paid for.
                    if !self.save(&rows[index]) {
                        rows[index] = waiting(&steps[index]);
                        goes_on = false;
                        break;
                    }
                    let (this, sender) = (&self, sender.clone());
                    let carry_out = move || {
                        let end = this.carry_out(index, input);
                        if sender.send(end).is_err() {
                            tracing::error!("nobody waits for the end of a step");
                        }
                    };
                    let spawned = thread::Builder::new()
                        .name(format!("step {}", steps[index].id))
                        .spawn_scoped(scope, carry_out);
                    match spawned {
                        Ok(_) => running += 1,
                        Err(error) => {
                            let row = &mut rows[index];
                            row.state = State::Failed;
                            row.ended = Some(SystemTime::now());
                            row.error = Some(format!("It could not begin: {error}"));
                            self.save(row);
                            goes_on = false;
                        }
                    }
                }
                if running == 0 {
                    break;
                }
                let Ok(end) = ended.recv() else {
                    break;
                };
                running -= 1;
                let row = &mut rows[end.index];
                self.finish(row, end);
                let is_saved = self.save(row);
                goes_on &= is_saved && row.state == State::Done;
            }
        });
        self.end(&rows);
    }

    fn finish(&self, row: &mut StepRow, end: Ended) {
        row.cost_usd = end.cost_usd;
        row.output = end.output;
        row.state = match (&end.error, self.stop.is_stopped()) {
            (None, _) => State::Done,
            // The end of the run says why, see `end`.
            (Some(_), true) if self.shared.is_ending() => return,
            (Some(_), true) => State::Cancelled,
            (Some(_), false) => State::Failed,
        };
        row.ended = Some(SystemTime::now());
        if row.state == State::Failed {
            row.error = end.error;
        }
        tracing::info!(run = %self.id, step = row.step, state = ?row.state, "a step has ended");
    }

    fn end(self, rows: &[StepRow]) {
        let (now, table) = (SystemTime::now(), &self.shared.table);
        let is_done = rows.iter().all(|it| it.state == State::Done);
        let written = if self.shared.is_ending() && !is_done {
            table.interrupt_run(&self.id, INTERRUPTED, now)
        } else {
            let state = if is_done {
                State::Done
            } else if self.stop.is_stopped()
                && rows.iter().all(|it| it.state != State::Failed)
            {
                State::Cancelled
            } else {
                State::Failed
            };
            table.end_run(&self.id, state, now)
        };
        if let Err(error) = written {
            // The next start finds it as interrupted.
            let error = &error as &dyn std::error::Error;
            tracing::error!(run = %self.id, error, "the end of a run is not saved");
        }
        if let Err(error) = fs::remove_dir(&self.empty) {
            tracing::debug!(run = %self.id, %error, "the empty folder of a run stays");
        }
        drop(self.lock);
        self.shared.forget(&self.id);
        self.shared.tell(&self.workspace);
        self.shared.changed.send(&News::Ended {
            workspace: self.workspace.clone(),
            run: self.id.clone(),
        });
    }

    /// Whether it is on the disk.
    fn save(&self, row: &StepRow) -> bool {
        let saved = self.shared.table.set_run_step(&self.id, row);
        if let Err(error) = &saved {
            let error = error as &dyn std::error::Error;
            tracing::error!(run = %self.id, step = row.step, error, "a step is not saved");
        }
        self.shared.tell(&self.workspace);
        saved.is_ok()
    }

    /// The input put together from the outputs of the steps before. The check of the workflow has made
    /// sure that each property has one source.
    fn input_of(
        &self,
        step: &StepDefinition,
        steps: &[StepDefinition],
        rows: &[StepRow],
    ) -> Option<Value> {
        let shape = self.checked.shape(step.input.as_ref()?);
        let sources: Vec<_> = step
            .from
            .iter()
            .filter_map(|from| match from.as_str() {
                RUN => self.input.as_ref(),
                from => {
                    let index = steps.iter().position(|it| it.id == from)?;
                    rows[index].output.as_ref()
                }
            })
            .collect();
        let fields = shape.properties().filter_map(|name| {
            let value = sources.iter().find_map(|it| it.get(name))?;
            Some((name.clone(), value.clone()))
        });
        Some(Value::Object(fields.collect::<Map<_, _>>()))
    }

    /// The pages that the step takes from the input of the run.
    fn pages_of(&self, step: &StepDefinition) -> Vec<(String, String)> {
        let input = step.input.as_ref().map(|name| self.checked.shape(name));
        let input = input.filter(|_| step.from.iter().any(|it| it == RUN));
        input.map_or_default(|shape| self.pages.of(|it| shape.has(it)))
    }

    fn carry_out(&self, index: usize, input: Option<Value>) -> Ended {
        let step = &self.checked.definition.steps[index];
        let shared = self.shared.clone();
        let workspace = self.workspace.clone();
        let said = Work::keeping(Said::new(&self.folder, &step.id), move || {
            shared.tell(&workspace);
        });
        let work = Work::new(
            input,
            self.pages_of(step),
            self.cwd.clone(),
            self.empty.clone(),
            self.stop.clone(),
            said,
        );
        // What the hook of panics has written down has its place in the code.
        let result = catch_unwind(AssertUnwindSafe(|| self.attempt(step, &work)));
        let (output, error) = result.unwrap_or_else(|_| {
            let brick = &step.brick;
            (
                None,
                Some(format!("The brick {brick} has a fault, see the journal")),
            )
        });
        let cost_usd = *work.cost_usd.lock();
        Ended {
            index,
            output,
            error,
            cost_usd,
        }
    }

    fn attempt(
        &self,
        step: &StepDefinition,
        work: &Work,
    ) -> (Option<Value>, Option<String>) {
        let Some((_, _, brick)) = self.shared.bricks.get(&step.brick) else {
            return (None, Some(format!("There is no brick {}", step.brick)));
        };
        let input = step.input.as_ref().map(|name| self.checked.shape(name));
        if let (Some(shape), Some(value)) = (input, &work.input)
            && let Some(problem) = shape.problem(value)
        {
            let name = &shape.name;
            let error =
                format!("The input does not fit the schema {name}: {problem}");
            return (None, Some(error));
        }
        let shape = self.checked.shape(&step.output);
        let plan = Plan {
            settings: &step.settings,
            input,
            output: shape,
            workspace: &self.workspace,
        };
        let output = match brick.run(&plan, work) {
            Ok(output) => output,
            Err(error) => return (None, Some(error)),
        };
        let error = match shape.problem(&output) {
            Some(problem) => {
                let name = &shape.name;
                Some(format!(
                    "The output does not fit the schema {name}: {problem}"
                ))
            }
            None => self.write_record(step, &output).err(),
        };
        (Some(output), error)
    }

    fn write_record(
        &self,
        step: &StepDefinition,
        output: &Value,
    ) -> Result<(), String> {
        let Some(record) = &step.record else {
            return Ok(());
        };
        let key = record.key.as_ref().map(|name| match &output[name] {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        });
        let record = record::Record {
            kind: step.output.clone(),
            // A run has no project, so what it finds out is of the workspace.
            owner: Owner {
                workspace: self.workspace.clone(),
                project: None,
            },
            key,
            data: output.clone(),
            run: Some(self.id.to_string()),
        };
        let written = self.shared.records.write(vec![record]);
        written.map_err(|error| format!("The output is not a record: {error}"))
    }
}

/// The first step that waits and has nothing to wait for.
fn next(steps: &[StepDefinition], rows: &[StepRow]) -> Option<usize> {
    let is_done = |id: &str| {
        let index = steps.iter().position(|it| it.id == id);
        index.is_some_and(|index| rows[index].state == State::Done)
    };
    steps.iter().zip(rows).position(|(step, row)| {
        row.state == State::Waiting && step.needs().all(is_done)
    })
}
