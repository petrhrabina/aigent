//! The drafts of a run: what it wrote for the merge request.

use bridge::workflow::{ApproveDraft, Draft, Drafts, SendDrafts};
use floem::reactive::{SignalUpdate, SignalWith};

use super::{Loaded, Outcome, Place, Workflows};
use crate::format;

/// Whether the draft goes out with the next sending.
fn goes_out(draft: &Draft) -> bool {
    draft.approved && draft.sent_at.is_none()
}

impl Workflows {
    /// Shows or hides the drafts of a run.
    pub(crate) fn toggle_drafts(&self, run: &str) {
        self.forget(&Place::Drafts(run.to_string()));
        if self
            .drafts
            .with_untracked(|drafts| drafts.contains_key(run))
        {
            // What is written would be lost with it.
            if !self.is_editing_in(run) {
                self.drafts.update(|drafts| {
                    drafts.remove(run);
                });
            }
        } else {
            self.load_drafts(run);
        }
    }

    pub(super) fn reload_drafts(&self) {
        let open: Vec<String> = self
            .drafts
            .with_untracked(|drafts| drafts.keys().cloned().collect());
        for run in open {
            self.load_drafts(&run);
        }
    }

    pub(super) fn reload_drafts_of(&self, run: &str) {
        if self
            .drafts
            .with_untracked(|drafts| drafts.contains_key(run))
        {
            self.load_drafts(run);
        }
    }

    /// Reads the drafts of a run. Those there are stay until the answer.
    fn load_drafts(&self, run: &str) {
        self.drafts.update(|drafts| {
            if !matches!(drafts.get(run), Some(Loaded::Ready(_))) {
                drafts.insert(run.to_string(), Loaded::Loading);
            }
        });
        let this = self.clone();
        let run = run.to_string();
        let params = Drafts { run: run.clone() };
        self.ask(&params, move |answer| {
            let answer = match answer {
                Ok(list) => Loaded::Ready(list.drafts),
                Err(err) => Loaded::Failed(err.message),
            };
            this.drafts.update(|drafts| {
                // They can have been hidden since.
                if let Some(known) = drafts.get_mut(&run) {
                    *known = answer;
                }
            });
        });
    }

    /// The draft of a run. Tracked.
    pub(crate) fn draft(&self, run: &str, id: &str) -> Option<Draft> {
        self.drafts.with(|drafts| {
            let drafts = drafts.get(run)?.ready()?;
            drafts.iter().find(|draft| draft.id == id).cloned()
        })
    }

    /// How many drafts of a run are approved and not sent. Tracked.
    pub(crate) fn drafts_to_send(&self, run: &str) -> u32 {
        self.drafts.with(|drafts| {
            let drafts = drafts.get(run).and_then(Loaded::ready);
            let count = drafts.map_or(0, |drafts| {
                drafts.iter().filter(|draft| goes_out(draft)).count()
            });
            u32::try_from(count).unwrap_or(u32::MAX)
        })
    }

    fn is_editing_in(&self, run: &str) -> bool {
        self.editing.with_untracked(|editing| {
            editing.as_ref().is_some_and(|(edited, _)| edited == run)
        })
    }

    /// Approves a draft or takes the approval back. The text stays.
    pub(crate) fn approve(&self, run: &str, draft: &str, approved: bool) {
        self.change_draft(run, draft, approved, None);
    }

    /// Changes the text of a draft; an empty one brings back that of the agent. The editor
    /// closes when it is saved.
    pub(crate) fn save_draft(&self, run: &str, draft: &str, message: String) {
        let approved = self.drafts.with_untracked(|drafts| {
            let drafts = drafts.get(run).and_then(Loaded::ready);
            drafts.is_some_and(|drafts| {
                drafts
                    .iter()
                    .any(|known| known.id == draft && known.approved)
            })
        });
        self.change_draft(run, draft, approved, Some(message));
    }

    fn change_draft(
        &self,
        run: &str,
        draft: &str,
        approved: bool,
        message: Option<String>,
    ) {
        let edited = (run.to_string(), draft.to_string());
        let place = Place::Draft(edited.0.clone(), edited.1.clone());
        let is_text = message.is_some();
        let params = ApproveDraft {
            run: run.to_string(),
            draft: draft.to_string(),
            approved,
            message,
        };
        self.act(place, "Saving\u{2026}", &params, move |this, answer| {
            let Ok(answer) = answer else {
                return;
            };
            if is_text
                && this
                    .editing
                    .with_untracked(|editing| editing.as_ref() == Some(&edited))
            {
                this.editing.set(None);
            }
            this.drafts.update(|drafts| {
                if let Some(Loaded::Ready(drafts)) = drafts.get_mut(&edited.0)
                    && let Some(known) =
                        drafts.iter_mut().find(|known| known.id == edited.1)
                {
                    *known = answer.draft;
                }
            });
        });
    }

    /// Sends the approved drafts of a run, of which the user confirmed `count`.
    pub(crate) fn send_drafts(&self, run: &str, count: u32) {
        let place = Place::Drafts(run.to_string());
        if self.is_editing_in(run) {
            let message = "Save or discard the text you are editing first.";
            return self.tell(&place, Outcome::Failed(message.to_string()));
        }
        let params = SendDrafts {
            run: run.to_string(),
            count: Some(count),
        };
        let run = run.to_string();
        let sending = "Sending to GitLab\u{2026}";
        self.act(place.clone(), sending, &params, move |this, answer| {
            if let Ok(answer) = answer {
                let sent =
                    format!("Sent {} to GitLab.", format::drafts(answer.sent));
                this.tell(&place, Outcome::Done(sent));
            }
            // Also after an error, which can be that they are others than was shown.
            this.reload_drafts_of(&run);
        });
    }
}
