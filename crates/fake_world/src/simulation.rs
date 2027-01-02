//! A simulation of workflows. No agent is started, the state is counted from the time since the
//! start.

mod activity;
mod script;
pub(crate) mod written;

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use workflow::Definition;
use workflow::{Call, State, StepRun, Workflow, WorkflowId};

use script::{Script, StepScript};

/// A workflow that can be simulated.
#[derive(Clone)]
pub(crate) struct Simulation {
    pub workflow: Arc<Workflow>,
    pub definition: Arc<Value>,
    script: &'static Script,
}

/// What a run looks like at one moment.
pub struct Snapshot {
    pub state: State,
    pub elapsed: Duration,
    pub expected: Duration,
    pub steps: Vec<StepRun>,
}

impl Simulation {
    /// Finds a script by its id: `context`, `statics`, `review` or `release`.
    pub fn find(id: &str) -> Option<Self> {
        let script = Script::find(id)?;
        Some(Self {
            workflow: Arc::new(script.workflow()),
            definition: Arc::new(written::definition_of(script)),
            script,
        })
    }

    pub(crate) fn with_id(self, id: String) -> Self {
        let workflow = Workflow {
            id: WorkflowId::new(id),
            ..self.workflow.as_ref().clone()
        };
        Self {
            workflow: Arc::new(workflow),
            ..self
        }
    }

    /// A workflow that somebody has saved.
    pub fn of(id: &str, written: &Value, definition: &Definition) -> Self {
        let script = written::script_of(id, definition);
        Self {
            workflow: Arc::new(script.workflow()),
            definition: Arc::new(written.clone()),
            script,
        }
    }

    /// The state at the time `elapsed` from the start. `stopped_after` is the time when the user
    /// stopped it.
    pub fn snapshot(
        &self,
        elapsed: Duration,
        stopped_after: Option<Duration>,
    ) -> Snapshot {
        let expected = self.length();
        let elapsed = stopped_after.unwrap_or(elapsed).min(expected);
        let state = if elapsed >= expected {
            match self.script.fails {
                Some(_) => State::Failed,
                None => State::Done,
            }
        } else if stopped_after.is_some() {
            State::Cancelled
        } else {
            State::Running
        };

        Snapshot {
            state,
            elapsed,
            expected,
            steps: self
                .script
                .steps
                .iter()
                .map(|step| self.step(step, elapsed, state))
                .collect(),
        }
    }

    fn step(&self, step: &StepScript, elapsed: Duration, run: State) -> StepRun {
        let start = self.start(step);
        let length = Duration::from_secs(step.seconds);
        let failure = self
            .script
            .fails
            .as_ref()
            .filter(|failure| failure.step == step.name);

        let (state, ran) = match elapsed.checked_sub(start) {
            Some(ran) if ran >= length => match failure {
                Some(_) => (State::Failed, length),
                None => (State::Done, length),
            },
            Some(ran) if run == State::Running => (State::Running, ran),
            // After a failure or a stop the steps under way were cancelled.
            Some(ran) if !ran.is_zero() => (State::Cancelled, ran),
            _ => (State::Waiting, Duration::ZERO),
        };
        let calls: Vec<Call> = step
            .calls()
            .into_iter()
            .filter_map(|call| activity::call_after(call, ran, start))
            .collect();

        StepRun {
            error: failure
                .filter(|_| state == State::Failed)
                .map(|failure| failure.error.to_string()),
            state,
            start,
            elapsed: ran,
            calls,
            output: step.output.filter(|_| state == State::Done).cloned(),
        }
    }

    /// A step begins when all those it waits for have ended.
    fn start(&self, step: &StepScript) -> Duration {
        self.script
            .steps
            .iter()
            .filter(|other| step.needs.contains(&other.name))
            .map(|needed| self.end(needed))
            .max()
            .unwrap_or_default()
    }

    fn end(&self, step: &StepScript) -> Duration {
        self.start(step) + Duration::from_secs(step.seconds)
    }

    /// The whole length, for a workflow that fails until the end of the step it fails on.
    fn length(&self) -> Duration {
        let fails = self.script.fails.as_ref().map(|failure| failure.step);
        self.script
            .steps
            .iter()
            .filter(|step| fails.is_none_or(|name| step.name == name))
            .map(|step| self.end(step))
            .max()
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use State::{Cancelled, Done, Failed, Running, Waiting};

    fn seconds(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    fn states(snapshot: &Snapshot) -> Vec<State> {
        snapshot.steps.iter().map(|step| step.state).collect()
    }

    #[test]
    fn independent_steps_run_together_and_dependent_ones_wait() {
        let context = Simulation::find("context").unwrap();
        let first =
            |after| states(&context.snapshot(seconds(after), None))[..4].to_vec();

        assert_eq!(first(0), [Running, Waiting, Waiting, Waiting]);
        assert_eq!(first(2), [Done, Running, Running, Waiting]);
        // Timeline takes 4 s, History 5 s, the judge waits for both.
        assert_eq!(first(5), [Done, Done, Running, Waiting]);
        assert_eq!(first(6), [Done, Done, Done, Running]);
    }

    #[test]
    fn finished_run_keeps_its_time_and_cost() {
        let context = Simulation::find("context").unwrap();
        // The longest way through the dependencies: 1 + 5 + 4 + 4 + 3 + 3 + 1.
        assert_eq!(context.snapshot(seconds(20), None).state, Running);
        let end = context.snapshot(seconds(900), None);
        assert_eq!((end.state, end.elapsed), (Done, seconds(21)));
        let cost: f64 = end.steps.iter().map(StepRun::cost_usd).sum();
        assert!((cost - 1.28).abs() < 1e-9);
    }

    #[test]
    fn stopped_run_cancels_only_the_step_in_progress() {
        let context = Simulation::find("context").unwrap();
        let stopped = context.snapshot(seconds(900), Some(seconds(2)));
        assert_eq!(stopped.state, Cancelled);
        assert_eq!(states(&stopped)[..4], [Done, Cancelled, Cancelled, Waiting]);
        assert_eq!(stopped.steps[1].elapsed, seconds(1));
    }

    #[test]
    fn failed_step_ends_the_run_and_says_why() {
        let release = Simulation::find("release").unwrap();
        let end = release.snapshot(seconds(900), None);
        assert_eq!((end.state, end.elapsed), (Failed, seconds(10)));
        assert_eq!(states(&end), [Done, Done, Done, Failed, Waiting]);
        let errors: Vec<_> = end
            .steps
            .iter()
            .filter_map(|step| step.error.as_ref())
            .collect();
        assert_eq!(errors.len(), 1);
    }

    #[test]
    fn every_needed_step_comes_first() {
        for script in script::all() {
            for (ix, step) in script.steps.iter().enumerate() {
                for needed in step.needs {
                    assert!(
                        script.steps[..ix].iter().any(|other| other.name == *needed),
                        "{} needs {needed}",
                        step.name
                    );
                }
            }
        }
    }
}
