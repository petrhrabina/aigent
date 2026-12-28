//! The questions of the agent and what the user picks as the answers.

use std::{collections::BTreeMap, rc::Rc};

use bridge::agent::QuestionItem;
use floem::reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith};

/// Whether the questions were answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestionState {
    /// They wait for the user.
    Pending,
    /// The labels of the answers by the texts of the questions.
    Answered(BTreeMap<String, String>),
    /// Nobody needs the answers any more.
    Cancelled,
}

/// What the user picked for one question.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Picked {
    /// The places of the picked options, in their order.
    pub(crate) options: Vec<usize>,
    /// An answer in the user's own words.
    pub(crate) other: Option<String>,
}

impl Picked {
    fn is_empty(&self) -> bool {
        self.options.is_empty() && self.other.is_none()
    }
}

/// One to four questions, answered together. Cheap to clone; all clones are the same.
#[derive(Debug, Clone)]
pub struct QuestionData {
    /// What they are answered by.
    pub(crate) id: u64,
    /// The questions with their options.
    pub(crate) items: Rc<[QuestionItem]>,
    /// The place of the question that is shown.
    pub(crate) current: RwSignal<usize>,
    /// By the places of the questions.
    pub(crate) picked: RwSignal<Vec<Picked>>,
    /// Whether they were answered.
    pub(crate) state: RwSignal<QuestionState>,
}

impl QuestionData {
    pub(crate) fn new(scope: Scope, id: u64, items: Vec<QuestionItem>) -> Self {
        Self {
            id,
            current: scope.create_rw_signal(0),
            picked: scope.create_rw_signal(vec![Picked::default(); items.len()]),
            state: scope.create_rw_signal(QuestionState::Pending),
            items: items.into(),
        }
    }

    pub(crate) fn is_pending(&self) -> bool {
        self.state
            .with_untracked(|state| *state == QuestionState::Pending)
    }

    /// Picks option `option` of the question that is shown, or takes the pick back when more
    /// can be picked. An answer to a question of which one can be picked shows the next.
    pub(crate) fn pick(&self, option: usize) {
        let at = self.current.get_untracked();
        let Some(item) = self.items.get(at) else {
            return;
        };
        if option >= item.options.len() || !self.is_pending() {
            return;
        }
        self.picked.update(|picked| {
            let picked = &mut picked[at];
            if !item.multi_select {
                *picked = Picked {
                    options: vec![option],
                    other: None,
                };
            } else if let Some(place) =
                picked.options.iter().position(|of| *of == option)
            {
                picked.options.remove(place);
            } else {
                picked.options.push(option);
                picked.options.sort_unstable();
            }
        });
        // One with previews is looked at first.
        let previews = item.options.iter().any(|option| option.preview.is_some());
        if !item.multi_select && !previews {
            self.show_next();
        }
    }

    /// Answers the question that is shown in the user's own words. No words take the answer
    /// back.
    pub(crate) fn pick_other(&self, text: &str) {
        let at = self.current.get_untracked();
        let Some(item) = self.items.get(at) else {
            return;
        };
        let text = text.trim();
        self.picked.update(|picked| {
            let picked = &mut picked[at];
            picked.other = (!text.is_empty()).then(|| text.to_string());
            if !item.multi_select && picked.other.is_some() {
                picked.options.clear();
            }
        });
        if !text.is_empty() {
            self.show_next();
        }
    }

    /// Shows the next question without an answer, if there is one.
    pub(crate) fn show_next(&self) -> bool {
        let current = self.current.get_untracked();
        let next = self.picked.with_untracked(|picked| {
            let len = picked.len();
            (1..=len)
                .map(|step| (current + step) % len)
                .find(|at| picked[*at].is_empty())
        });
        if let Some(next) = next
            && next != current
        {
            self.current.set(next);
        }
        next.is_some()
    }

    /// Whether the question `at` has an answer. Reactive.
    pub(crate) fn has_answer(&self, at: usize) -> bool {
        self.picked.with(|picked| !picked[at].is_empty())
    }

    /// Whether the option of the question `at` is picked. Reactive.
    pub(crate) fn is_picked(&self, at: usize, option: usize) -> bool {
        self.picked
            .with(|picked| picked[at].options.contains(&option))
    }

    /// The answer to the question `at` in the user's own words. Reactive.
    pub(crate) fn other(&self, at: usize) -> Option<String> {
        self.picked.with(|picked| picked[at].other.clone())
    }

    /// Whether every question has an answer. Reactive.
    pub(crate) fn is_complete(&self) -> bool {
        self.picked
            .with(|picked| picked.iter().all(|picked| !picked.is_empty()))
    }

    /// The labels of the answers by the texts of the questions.
    pub(crate) fn answers(&self) -> BTreeMap<String, String> {
        self.picked.with_untracked(|picked| {
            self.items
                .iter()
                .zip(picked)
                .map(|(item, picked)| {
                    let labels = picked
                        .options
                        .iter()
                        .map(|option| item.options[*option].label.as_str())
                        .chain(picked.other.as_deref())
                        .collect::<Vec<_>>();
                    (item.question.clone(), labels.join(", "))
                })
                .collect()
        })
    }
}
