//! What the threads run with: the account, the mode, the model and the effort, and the use of
//! the account.

use std::time::{Duration, Instant};

use bridge::session::{PromptResponse, StopReason};
use bridge::{
    RpcError,
    agent::{Choice, New, Options, Profiles, Usage},
};
use floem::reactive::{Effect, SignalGet, SignalUpdate, SignalWith};

use super::{AgentPanelData, NOT_OPEN};
use crate::{
    backend::request,
    setup::{Account, Chosen, Picker, Picking, QUOTA_REFRESH, Setting},
    thread::{ThreadData, ThreadPhase},
};

/// The use of an account is not asked for again sooner than this after a turn.
const QUOTA_REST: Duration = Duration::from_secs(60);

impl AgentPanelData {
    // -- the choices ---------------------------------------------------------

    /// Shows the choices of `what`, or hides them when they are shown.
    pub fn toggle_picker(&self, what: Picker) {
        if !self.can_start() {
            return;
        }
        let picking = self.setup.picking;
        if picking.get_untracked().is_some_and(|of| of.what == what) {
            return picking.set(None);
        }
        self.menu_open.set(false);
        self.renaming.set(None);
        picking.set(Some(Picking { what, at: None }));
        match what {
            Picker::Setting(_) => self.want_options(),
            Picker::Profile => self.ask_profiles(),
        }
        if let Some(input) = self.input() {
            (input.focus)();
        }
    }

    pub(crate) fn close_picker(&self) {
        if self.setup.picking.with_untracked(Option::is_some) {
            self.setup.picking.set(None);
        }
    }

    /// Makes the options of the shown thread known, if there is nothing to choose from.
    fn want_options(&self) {
        let thread = self.thread();
        if Effect::untrack(|| self.offered(&thread)).is_some() {
            return;
        }
        match thread.phase.get_untracked() {
            ThreadPhase::Opening => thread.wants_options.set(true),
            ThreadPhase::Open => self.start_agent(&thread),
            _ => {
                thread.wants_options.set(true);
                self.ensure_open(&thread);
            }
        }
    }

    /// Starts the agent of a thread that was only read, which tells the options.
    pub(super) fn start_agent(&self, thread: &ThreadData) {
        let this = self.clone();
        let started = thread.clone();
        self.configure(thread, move |done| {
            if let Err(err) = done {
                this.close_picker();
                started.failed(format!("The agent did not start: {}", err.message));
            }
        });
    }

    /// What `thread` can choose from: its own options, or those a thread of its account had.
    /// Reactive.
    pub(crate) fn offered(&self, thread: &ThreadData) -> Option<Options> {
        thread.options.get().or_else(|| {
            let account = self.setup.resolved(thread.profile.get());
            self.setup.known.with(|known| known.get(&account).cloned())
        })
    }

    /// Whether the shown thread has `setting`; `true` while that is not known. Reactive.
    pub(crate) fn has_setting(&self, setting: Setting) -> bool {
        let thread = self.active.get();
        let Some(options) = self.offered(&thread) else {
            return setting != Setting::Effort;
        };
        // Another model may have other efforts, which its agent tells.
        let is_of_another_model = setting == Setting::Effort
            && thread.wanted.with(|wanted| {
                wanted.model.as_ref().is_some_and(|of| *of != options.model)
            });
        !is_of_another_model && !setting.choices(&options).is_empty()
    }

    /// The id of what the shown thread runs with, or will. Reactive.
    fn current(&self, setting: Setting) -> Option<String> {
        let thread = self.active.get();
        let wanted = thread
            .wanted
            .with(|wanted| wanted.get(setting).map(str::to_string));
        wanted.or_else(|| {
            thread.options.with(|options| {
                setting.current(options.as_ref()?).map(str::to_string)
            })
        })
    }

    /// The name of what the shown thread runs with, or of the setting while that is not known.
    /// Reactive.
    pub(crate) fn setting_label(&self, setting: Setting) -> String {
        let Some(id) = self.current(setting) else {
            return setting.name().to_string();
        };
        let options = self.offered(&self.active.get());
        let choice = options.as_ref().and_then(|options| {
            setting.choices(options).iter().find(|of| of.id == id)
        });
        choice.map_or(id, |choice| choice.name.clone())
    }

    /// The choices that are shown and the id of the current one; `None` until they are known.
    /// Reactive.
    pub(crate) fn choices(
        &self,
        what: Picker,
    ) -> Option<(Vec<Choice>, Option<String>)> {
        match what {
            Picker::Setting(setting) => {
                let options = self.offered(&self.active.get())?;
                let choices = setting.choices(&options).to_vec();
                Some((choices, self.current(setting)))
            }
            Picker::Profile => {
                let list = self.setup.profiles.get()?;
                let choices = list.profiles.into_iter().map(|profile| Choice {
                    id: profile.id,
                    name: profile.name,
                    description: None,
                });
                let next = self.setup.resolved(self.setup.next_account());
                Some((choices.collect(), next))
            }
        }
    }

    /// The place of the choice Enter takes. Reactive.
    pub(crate) fn picked_at(&self) -> Option<usize> {
        let picking = self.setup.picking.get()?;
        let (choices, current) = self.choices(picking.what)?;
        let current = || {
            choices
                .iter()
                .position(|of| Some(&of.id) == current.as_ref())
        };
        let at = picking.at.or_else(current).unwrap_or(0);
        (!choices.is_empty()).then(|| at.min(choices.len() - 1))
    }

    /// Key handling for the arrows up and down in the input: they move in the choices and
    /// suggestions that are shown. In an empty message, up takes back the last message that waits,
    /// or brings back the ones sent before. Returns `true` when the key was used.
    pub fn on_move(&self, down: bool) -> bool {
        let Some(picking) = self.setup.picking.get_untracked() else {
            return self.move_in_suggestions(down) || self.recall_or_edit(down);
        };
        let choices = Effect::untrack(|| self.choices(picking.what));
        let count = choices.map_or(0, |(choices, _)| choices.len());
        if let Some(at) = Effect::untrack(|| self.picked_at()) {
            let step = if down { 1 } else { count - 1 };
            self.setup.picking.set(Some(Picking {
                at: Some((at + step) % count),
                ..picking
            }));
        }
        true
    }

    /// Makes the choice at `at` the one Enter takes.
    pub(crate) fn mark(&self, at: usize) {
        let picking = self.setup.picking.get_untracked();
        if let Some(picking) = picking.filter(|of| of.at != Some(at)) {
            let at = Some(at);
            self.setup.picking.set(Some(Picking { at, ..picking }));
        }
    }

    /// Takes the choice Enter takes. Returns whether choices are shown.
    pub(super) fn pick_current(&self) -> bool {
        let Some(picking) = self.setup.picking.get_untracked() else {
            return false;
        };
        let chosen = Effect::untrack(|| {
            let at = self.picked_at()?;
            let (choices, _) = self.choices(picking.what)?;
            Some(choices.get(at)?.id.clone())
        });
        if let Some(id) = chosen {
            self.pick(picking.what, &id);
        }
        true
    }

    /// The user has chosen `id` of `what`.
    pub(crate) fn pick(&self, what: Picker, id: &str) {
        // At once: the thread that is left must not be started because the choices have closed.
        Effect::batch(|| {
            self.close_picker();
            match what {
                Picker::Setting(setting) => self.choose(setting, id),
                Picker::Profile => self.new_thread_of(id),
            }
        });
        if let Some(input) = self.input() {
            (input.focus)();
        }
    }

    /// Makes the shown thread run with the choice `id`, at once when its agent runs, else as
    /// soon as it does.
    pub fn choose(&self, setting: Setting, id: &str) {
        let thread = self.thread();
        if Effect::untrack(|| self.current(setting)).as_deref() == Some(id) {
            return;
        }
        thread.wanted.update(|wanted| wanted.choose(setting, id));
        thread.chosen.update(|chosen| chosen.choose(setting, id));
        if thread.phase.get_untracked() == ThreadPhase::Open
            && thread.runs.get_untracked()
        {
            self.tell_wanted(&thread);
        }
    }

    /// Tells the agent what was chosen, which it did not know. The transcript says when it
    /// refuses.
    pub(super) fn tell_wanted(&self, thread: &ThreadData) {
        let told = thread.clone();
        self.configure(thread, move |done| match done {
            // The bridge was started again since: the next message opens the thread, with this.
            Err(err) if err.code == NOT_OPEN => told.reopens(),
            Err(err) => told.failed(format!(
                "What the thread runs with was not changed: {}",
                err.message
            )),
            Ok(()) => {}
        });
    }

    /// Tells the agent of `thread` what it does not know yet, which starts it, and calls `then`.
    /// What it refuses is forgotten.
    fn configure(
        &self,
        thread: &ThreadData,
        then: impl FnOnce(Result<(), RpcError>) + 'static,
    ) {
        let Some(id) = thread.id.get_untracked() else {
            return;
        };
        let sent = thread.wanted.get_untracked();
        let this = self.clone();
        let thread = thread.clone();
        request(&*self.backend, &sent.request(id), move |done| {
            if !this.is_kept(&thread) {
                return;
            }
            let not_open = matches!(&done, Err(err) if err.code == NOT_OPEN);
            if !not_open {
                thread.wanted.update(|wanted| wanted.told(&sent));
            }
            if done.is_err() && !not_open {
                thread.chosen.update(|chosen| chosen.told(&sent));
            }
            then(done.map(|configured| {
                this.options_known(&thread, configured.options);
            }));
        });
    }

    /// Tells the agent what was chosen while it did not run, and then calls `send`. The message
    /// is not sent when the agent refuses: it would be answered by another model, or with more
    /// rights than the user wants.
    pub(super) fn configured(
        &self,
        thread: &ThreadData,
        send: impl FnOnce(&Self) + 'static,
    ) {
        if thread.wanted.with_untracked(Chosen::is_empty) {
            return send(self);
        }
        let this = self.clone();
        let of = thread.clone();
        self.configure(thread, move |done| match done {
            _ if of.cancelling.get_untracked() => {
                this.turn_ended(
                    &of,
                    Ok(PromptResponse {
                        stop_reason: StopReason::Cancelled,
                        usage: None,
                    }),
                );
            }
            Err(err) if err.code != NOT_OPEN => {
                this.turn_ended(
                    &of,
                    Err(RpcError {
                        message: format!(
                            "The message was not sent: {}",
                            err.message
                        ),
                        ..err
                    }),
                );
            }
            // A thread that is not open is opened by the message.
            _ => send(&this),
        });
    }

    /// The agent of `thread` runs with `options`.
    pub(super) fn options_known(&self, thread: &ThreadData, options: Options) {
        let account = Effect::untrack(|| self.setup.resolved(thread.profile.get()));
        self.setup.known.update(|known| {
            known.insert(account, options.clone());
        });
        thread.options.set(Some(options));
        thread.runs.set(true);
        self.refresh_quota(thread, QUOTA_REFRESH);
    }

    // -- the accounts --------------------------------------------------------

    /// Asks for the accounts, once for each start of the bridge.
    pub(super) fn ask_profiles(&self) {
        if std::mem::replace(&mut self.inner.borrow_mut().asked.profiles, true) {
            return;
        }
        let this = self.clone();
        request(&*self.backend, &Profiles {}, move |list| {
            match list {
                Ok(list) => this.setup.profiles.set(Some(list)),
                Err(err) if err.code == RpcError::METHOD_NOT_FOUND => {
                    tracing::debug!("agent_ui: the agent has no accounts: {err}");
                }
                Err(err) => {
                    this.inner.borrow_mut().asked.profiles = false;
                    tracing::warn!("agent_ui: the accounts are not known: {err}");
                }
            }
            let waiting = std::mem::take(&mut this.inner.borrow_mut().need_profiles);
            for thread in waiting {
                if this.is_kept(&thread) {
                    this.request_new(&thread);
                }
            }
        });
    }

    /// Asks the bridge for the new `thread`. An account that was chosen in the past may be gone,
    /// so that waits until the accounts are known.
    pub(super) fn open_new(&self, thread: &ThreadData) {
        let is_known = self.setup.profiles.with_untracked(Option::is_some);
        let is_asked = self.inner.borrow().asked.profiles;
        if thread.profile.with_untracked(Option::is_some) && !is_known && is_asked {
            let thread = thread.clone();
            return self.inner.borrow_mut().need_profiles.push(thread);
        }
        self.request_new(thread);
    }

    fn request_new(&self, thread: &ThreadData) {
        let account = thread.profile.get_untracked();
        let account = Effect::untrack(|| self.setup.still_there(account));
        thread.profile.set(account.clone());
        let sent = thread.wanted.get_untracked();
        let new = New {
            cwd: thread.cwd.to_path_buf(),
            profile: account,
            model: sent.model.clone(),
            effort: sent.effort.clone(),
            mode: sent.mode.clone(),
        };
        let this = self.clone();
        let thread = thread.clone();
        request(&*self.backend, &new, move |opened| {
            if opened.is_ok() && this.is_kept(&thread) {
                thread.wanted.update(|wanted| wanted.told(&sent));
            }
            this.opened(&thread, opened);
        });
    }

    /// Shows a new thread of the account `id`, which is the one of new threads from now on.
    /// What is written in a new thread that is shown goes with it.
    pub fn new_thread_of(&self, id: &str) {
        self.setup.preferred.set(Some(id.to_string()));
        if let Some(store) = &self.options.store {
            store.save_profile(id);
        }
        let before = self.thread();
        let account = Effect::untrack(|| self.setup.resolved(before.profile.get()));
        if !before.is_blank() || *before.cwd != *self.options.cwd {
            return self.new_thread();
        }
        self.menu_open.set(false);
        if account.as_deref() == Some(id) {
            return;
        }
        if before.phase.get_untracked() == ThreadPhase::New {
            before.profile.set(Some(id.to_string()));
            return;
        }
        let thread = self.add(self.options.cwd.clone(), None);
        if let Some(input) = self.input() {
            thread.unsent.draft.set(Effect::untrack(|| (input.text)()));
            let images = before.unsent.images;
            thread.unsent.images.set(images.get_untracked());
            images.set(Vec::new());
            (input.set)("");
        }
        self.show(thread);
    }

    /// The name of the account of the shown thread, when there are more of them. Reactive.
    pub(crate) fn account_name(&self) -> Option<String> {
        let account = self.account_of(&self.active.get())?;
        self.setup.account_name(&account)
    }

    /// The account of `thread`; `None` when it is not known which one it is. Reactive.
    fn account_of(&self, thread: &ThreadData) -> Option<Account> {
        let account = thread.profile.get();
        let has_more = self.setup.profiles.with(|profiles| {
            profiles
                .as_ref()
                .is_some_and(|list| list.profiles.len() > 1)
        });
        // The default one is of new threads, a stored one says which it has.
        let is_unknown = account.is_none() && thread.is_stored && has_more;
        (!is_unknown).then(|| self.setup.resolved(account))
    }

    /// The bridge has listed threads: those that are open learn of their accounts.
    pub(super) fn accounts_listed(&self) {
        for thread in self.all() {
            let id = thread.id.get_untracked();
            if thread.is_stored
                && thread.profile.with_untracked(Option::is_none)
                && let Some(known) = id.and_then(|id| self.threads.find(&id))
                && known.profile.is_some()
            {
                thread.profile.set(known.profile);
                self.refresh_quota(&thread, QUOTA_REFRESH);
            }
        }
    }

    /// Asks which account a stored thread has, if that is not known.
    pub(super) fn want_account(&self, thread: &ThreadData) {
        if Effect::untrack(|| self.account_of(thread)).is_none() {
            self.list_threads(&thread.cwd, false);
        }
    }

    // -- the use of an account -----------------------------------------------

    /// Asks how much of the account of `thread` is used, unless that was asked less than `rest`
    /// ago. Only while the agent runs: one would be started for it otherwise.
    fn refresh_quota(&self, thread: &ThreadData, rest: Duration) {
        if !thread.runs.get_untracked()
            || thread.phase.get_untracked() != ThreadPhase::Open
        {
            return;
        }
        let Some(account) = Effect::untrack(|| self.account_of(thread)) else {
            return;
        };
        {
            let asked = &mut self.inner.borrow_mut().asked;
            let last = asked.quotas.get(&account);
            if asked.no_quotas || last.is_some_and(|last| last.elapsed() < rest) {
                return;
            }
            asked.quotas.insert(account.clone(), Instant::now());
        }
        let usage = Usage {
            profile: account.clone(),
        };
        let this = self.clone();
        request(&*self.backend, &usage, move |usage| match usage {
            Ok(usage) => this.setup.quotas.update(|quotas| {
                quotas.insert(account, usage.windows);
            }),
            Err(err) if err.code == RpcError::METHOD_NOT_FOUND => {
                this.inner.borrow_mut().asked.no_quotas = true;
            }
            Err(err) => {
                tracing::warn!("agent_ui: the use of the account: {err}");
            }
        });
    }

    /// A turn of `thread` has used something of its account.
    pub(super) fn quota_used(&self, thread: &ThreadData) {
        self.refresh_quota(thread, QUOTA_REST);
    }

    /// Asks for the use of the account of the shown thread again. Returns `false` when the
    /// panel is gone.
    pub(crate) fn refresh_shown_quota(&self) -> bool {
        let Some(shown) = self.shown.try_get_untracked() else {
            return false;
        };
        if shown {
            self.refresh_quota(&self.thread(), Duration::ZERO);
        }
        true
    }

    /// How much of the account of the shown thread is used; `None` while that is not known,
    /// empty for one without limits. Reactive.
    pub(crate) fn quota(&self) -> Option<Vec<bridge::agent::UsageWindow>> {
        let account = self.account_of(&self.active.get())?;
        self.setup
            .quotas
            .with(|quotas| quotas.get(&account).cloned())
    }
}
