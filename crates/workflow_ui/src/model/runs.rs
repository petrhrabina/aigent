//! The runs, their steps and what is done with them.

use bridge::workflow::{Archive, Cancel, Changed, Run, RunState, Runs, Show, Step};
use floem::reactive::{SignalGet, SignalUpdate, SignalWith};

use super::{Loaded, Place, RunList, Service, Workflows};

/// How many runs are read at once.
const PAGE: u32 = 30;

impl Workflows {
    /// Reads the newest runs of `task`, or of all tasks, unless they have been read.
    pub(super) fn need_runs(&self, task: Option<String>) {
        let is_known = self.lists.with_untracked(|lists| {
            lists
                .get(&task)
                .is_some_and(|list| list.is_ready || list.is_loading)
        });
        if !is_known {
            self.load_runs(task, None);
        }
    }

    /// Reads the runs that follow those that are listed.
    pub(crate) fn load_older_runs(&self, task: Option<String>) {
        let next = self.lists.with_untracked(|lists| {
            let list = lists.get(&task)?;
            if list.is_loading {
                return None;
            }
            list.next.clone()
        });
        if let Some(next) = next {
            self.load_runs(task, Some(next));
        }
    }

    pub(super) fn reload_runs(&self) {
        let mut lists: Vec<Option<String>> = self
            .lists
            .with_untracked(|lists| lists.keys().cloned().collect());
        if !lists.contains(&None) {
            // The tasks show what runs.
            lists.push(None);
        }
        for list in lists {
            self.load_runs(list, None);
        }
        let open: Vec<String> = self
            .steps
            .with_untracked(|steps| steps.keys().cloned().collect());
        for run in open {
            self.load_steps(&run);
        }
    }

    fn load_runs(&self, task: Option<String>, cursor: Option<String>) {
        let is_first = cursor.is_none();
        self.update_list(&task, |list| {
            list.is_loading = true;
            list.error = None;
        });
        let params = Runs {
            task: task.clone(),
            limit: Some(PAGE),
            cursor,
        };
        let this = self.clone();
        self.ask(&params, move |answer| {
            let page = match answer {
                Ok(page) => page,
                Err(err) => {
                    return this.update_list(&task, |list| {
                        list.is_loading = false;
                        list.error = Some(err.message);
                    });
                }
            };
            this.update_list(&task, |list| {
                if is_first {
                    // The answer is all there is up to its end, so older pages are read again.
                    list.runs.clear();
                }
                list.next = page.next_cursor;
                list.is_loading = false;
                list.is_ready = true;
            });
            for run in page.runs {
                this.take_run_into(run, std::slice::from_ref(&task));
            }
        });
    }

    fn update_list(&self, task: &Option<String>, change: impl FnOnce(&mut RunList)) {
        self.lists.update(|lists| {
            change(lists.entry(task.clone()).or_default());
        });
    }

    /// The runs of `task`, or of all tasks. Tracked.
    pub(crate) fn run_list(&self, task: &Option<String>) -> RunList {
        self.lists
            .with(|lists| lists.get(task).cloned())
            .unwrap_or_default()
    }

    /// The run with `id`. Tracked.
    pub(crate) fn run(&self, id: &str) -> Option<Run> {
        self.runs.with(|runs| runs.get(id).cloned())
    }

    /// The ids of the known runs for which `is_wanted`, the newest first. Tracked.
    pub(crate) fn known_runs(
        &self,
        is_wanted: impl Fn(&Run) -> bool,
    ) -> Vec<String> {
        self.runs.with(|runs| {
            let mut found: Vec<&Run> =
                runs.values().filter(|run| is_wanted(run)).collect();
            found.sort_by(|a, b| {
                b.started_at.cmp(&a.started_at).then(a.id.cmp(&b.id))
            });
            found.into_iter().map(|run| run.id.clone()).collect()
        })
    }

    pub fn run_changed(&self, changed: Changed) {
        let id = changed.run.id.clone();
        if let Some(step) = changed.step {
            self.take_step(&id, step);
        } else {
            // It can be a draft that has changed.
            self.reload_drafts_of(&id);
        }
        self.take_run(changed.run);
    }

    /// Remembers a run the bridge told about, in the lists it belongs to.
    pub(super) fn take_run(&self, run: Run) {
        let lists = [None, Some(run.task.clone())];
        self.take_run_into(run, &lists);
    }

    fn take_run_into(&self, run: Run, lists: &[Option<String>]) {
        self.tick();
        let id = run.id.clone();
        let known = self.runs.with_untracked(|runs| runs.get(&id).cloned());
        let has_ended = |run: &Run| run.state != RunState::Running;
        // An answer can have been on its way when the end of the run was told.
        let is_late = known.as_ref().is_some_and(has_ended) && !has_ended(&run);
        let ends_now =
            known.is_some_and(|known| !has_ended(&known)) && has_ended(&run);
        for list in lists {
            self.list_run(list, &run);
        }
        let runs_on = !has_ended(&run) && !is_late;
        if !is_late {
            self.runs.update(|runs| {
                runs.insert(id.clone(), run);
            });
        }
        let steps = self.steps.with_untracked(|steps| steps.get(&id).cloned());
        let needs_steps = match steps {
            // Those of a run that goes on are shown.
            None | Some(Loaded::Failed(_)) => {
                runs_on
                    && self.lost.with_untracked(Option::is_none)
                    // They are read when the panel is opened.
                    && self.service.get_untracked() == Service::Ready
            }
            // The last changes of the steps can be missing.
            Some(Loaded::Loading | Loaded::Ready(_)) => ends_now,
        };
        if needs_steps {
            self.load_steps(&id);
        }
    }

    /// Puts a run among those of `list`, if they have been read.
    fn list_run(&self, list: &Option<String>, run: &Run) {
        let place = self.lists.with_untracked(|lists| {
            let list = lists.get(list)?;
            if !list.is_ready || list.runs.contains(&run.id) {
                return None;
            }
            let is_older = |id: &String| {
                self.runs.with_untracked(|runs| {
                    runs.get(id)
                        .is_some_and(|known| known.started_at < run.started_at)
                })
            };
            let end = list.runs.len();
            Some(list.runs.iter().position(is_older).unwrap_or(end))
        });
        if let Some(place) = place {
            self.update_list(list, |list| list.runs.insert(place, run.id.clone()));
        }
    }

    /// Shows or hides the steps of a run.
    pub(crate) fn toggle_run(&self, id: &str) {
        let is_open = self.open_runs.with_untracked(|open| open.contains(id));
        self.open_runs.update(|open| {
            if is_open {
                open.remove(id);
            } else {
                open.insert(id.to_string());
            }
        });
        let is_known = self
            .steps
            .with_untracked(|steps| matches!(steps.get(id), Some(Loaded::Ready(_))));
        if !is_open && !is_known {
            self.load_steps(id);
        }
    }

    /// Reads a run with its steps. Those there are stay until the answer.
    fn load_steps(&self, id: &str) {
        self.steps.update(|steps| {
            if !matches!(steps.get(id), Some(Loaded::Ready(_))) {
                steps.insert(id.to_string(), Loaded::Loading);
            }
        });
        let this = self.clone();
        let id = id.to_string();
        let params = Show { run: id.clone() };
        self.ask(&params, move |answer| {
            let (steps, run) = match answer {
                Ok(detail) => (Loaded::Ready(detail.steps), Some(detail.run)),
                Err(err) => (Loaded::Failed(err.message), None),
            };
            this.steps.update(|known| {
                known.insert(id, steps);
            });
            if let Some(run) = run {
                this.take_run(run);
            }
        });
    }

    fn take_step(&self, run: &str, step: Step) {
        let shows = self.steps.with_untracked(|steps| {
            matches!(steps.get(run), Some(Loaded::Ready(_)))
        });
        if !shows {
            return;
        }
        self.steps.update(|steps| {
            if let Some(Loaded::Ready(steps)) = steps.get_mut(run) {
                match steps.iter_mut().find(|known| known.id == step.id) {
                    Some(known) => *known = step,
                    None => steps.push(step),
                }
            }
        });
    }

    /// Stops a run.
    pub(crate) fn cancel(&self, id: &str) {
        let params = Cancel {
            run: id.to_string(),
        };
        let place = Place::Run(id.to_string());
        let id = id.to_string();
        self.act(place, "Stopping\u{2026}", &params, move |this, _| {
            // Also after an error: the run can have ended by itself.
            this.load_steps(&id);
        });
    }

    pub(crate) fn archive_run(&self, id: &str) {
        let params = Archive {
            run: id.to_string(),
        };
        let place = Place::Run(id.to_string());
        let id = id.to_string();
        self.act(place, "Archiving\u{2026}", &params, move |this, answer| {
            if answer.is_err() {
                return;
            }
            this.tick();
            let now = this.now.get_untracked().to_rfc3339();
            this.runs.update(|runs| {
                if let Some(run) = runs.get_mut(&id) {
                    run.archived_at.get_or_insert(now);
                }
            });
        });
    }
}
