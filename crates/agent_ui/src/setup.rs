//! What a thread runs with: what can be chosen, what was chosen before its agent could be told,
//! and how much of the account is used.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use crate::compose::Draft;
use bridge::agent::{Choice, Configure, Options, ProfileList, UsageWindow};
use bridge::session::SessionId;
use floem::reactive::{RwSignal, Scope, SignalGet, SignalWith};

/// How often the use of the account is asked for without a turn: other programs use it too.
pub(crate) const QUOTA_REFRESH: Duration = Duration::from_secs(300);

/// Something a thread runs with that the user can change at any time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    /// What the agent may do without asking.
    Mode,
    /// The model.
    Model,
    /// How much the model thinks. Not every model has it.
    Effort,
}

impl Setting {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Setting::Mode => "Mode",
            Setting::Model => "Model",
            Setting::Effort => "Effort",
        }
    }

    pub(crate) fn choices(self, options: &Options) -> &[Choice] {
        match self {
            Setting::Mode => &options.modes,
            Setting::Model => &options.models,
            Setting::Effort => &options.efforts,
        }
    }

    /// The id of the choice the thread runs with.
    pub(crate) fn current(self, options: &Options) -> Option<&str> {
        match self {
            Setting::Mode => Some(&options.mode),
            Setting::Model => Some(&options.model),
            Setting::Effort => options.effort.as_deref(),
        }
    }
}

/// What the user can be choosing from in the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picker {
    /// Something the shown thread runs with.
    Setting(Setting),
    /// The account of a new thread.
    Profile,
}

/// A list of choices that is shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Picking {
    pub(crate) what: Picker,
    /// The choice Enter takes, once the user has moved to one. The current one until then.
    pub(crate) at: Option<usize>,
}

/// Ids of the choices of the user, those that were made.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Chosen {
    pub(crate) mode: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
}

impl Chosen {
    pub(crate) fn get(&self, setting: Setting) -> Option<&str> {
        match setting {
            Setting::Mode => self.mode.as_deref(),
            Setting::Model => self.model.as_deref(),
            Setting::Effort => self.effort.as_deref(),
        }
    }

    pub(crate) fn choose(&mut self, setting: Setting, id: &str) {
        let id = Some(id.to_string());
        match setting {
            Setting::Mode => self.mode = id,
            Setting::Model => {
                self.model = id;
                // It was an effort of another model.
                self.effort = None;
            }
            Setting::Effort => self.effort = id,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Forgets what `told` has too: the agent knows it, or has refused it.
    pub(crate) fn told(&mut self, told: &Chosen) {
        let forget = |own: &mut Option<String>, told: &Option<String>| {
            if own == told {
                *own = None;
            }
        };
        forget(&mut self.mode, &told.mode);
        forget(&mut self.model, &told.model);
        forget(&mut self.effort, &told.effort);
    }

    /// What `options` have in place of what was chosen: the agent changes the mode itself too.
    pub(crate) fn as_in(&self, options: &Options) -> Self {
        let now = |setting: Setting| {
            self.get(setting)?;
            setting.current(options).map(str::to_string)
        };
        Self {
            mode: now(Setting::Mode),
            model: now(Setting::Model),
            effort: now(Setting::Effort),
        }
    }

    pub(crate) fn request(&self, thread: SessionId) -> Configure {
        Configure {
            thread,
            model: self.model.clone(),
            effort: self.effort.clone(),
            mode: self.mode.clone(),
        }
    }
}

/// An account by the id of its profile; `None` is the default one of the bridge.
pub(crate) type Account = Option<String>;

/// What the panel knows about what threads run with. Cheap to copy; all copies are the same.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Setup {
    /// The choices that are shown.
    pub(crate) picking: RwSignal<Option<Picking>>,
    /// The accounts, once the bridge told them.
    pub(crate) profiles: RwSignal<Option<ProfileList>>,
    /// The account of the next new thread, as the user chose it.
    pub(crate) preferred: RwSignal<Account>,
    /// The options a thread of the account had last: what one whose agent does not run yet
    /// can probably choose from.
    pub(crate) known: RwSignal<HashMap<Account, Options>>,
    /// How much of the account is used.
    pub(crate) quotas: RwSignal<HashMap<Account, Vec<UsageWindow>>>,
}

impl Setup {
    pub(crate) fn new(cx: Scope, preferred: Account) -> Self {
        Self {
            picking: cx.create_rw_signal(None),
            profiles: cx.create_rw_signal(None),
            preferred: cx.create_rw_signal(preferred),
            known: cx.create_rw_signal(HashMap::new()),
            quotas: cx.create_rw_signal(HashMap::new()),
        }
    }

    /// The name of the account, when there are more of them to tell apart. Reactive.
    pub(crate) fn account_name(&self, account: &Account) -> Option<String> {
        self.profiles.with(|profiles| {
            let list = profiles.as_ref().filter(|list| list.profiles.len() > 1)?;
            let id = account.as_ref().unwrap_or(&list.default);
            let profile = list.profiles.iter().find(|of| of.id == *id)?;
            Some(profile.name.clone())
        })
    }

    /// The account of the next new thread. One that is not there any more is not used.
    /// Reactive.
    pub(crate) fn next_account(&self) -> Account {
        self.still_there(self.preferred.get())
    }

    /// The account, or the default one when it is known not to be there. Reactive.
    pub(crate) fn still_there(&self, account: Account) -> Account {
        account.filter(|id| {
            self.profiles.with(|profiles| {
                profiles.as_ref().is_none_or(|list| {
                    list.profiles.iter().any(|profile| profile.id == *id)
                })
            })
        })
    }

    /// The account with its id also when it is the default one, once that is known. Reactive.
    pub(crate) fn resolved(&self, account: Account) -> Account {
        account.or_else(|| {
            self.profiles
                .with(|profiles| profiles.as_ref().map(|list| list.default.clone()))
        })
    }
}

/// What was asked of the bridge about the accounts.
#[derive(Debug, Default)]
pub(crate) struct AskedOnce {
    pub(crate) profiles: bool,
    /// When the use of an account was asked for the last time.
    pub(crate) quotas: HashMap<Account, Instant>,
    /// The backend has no quotas.
    pub(crate) no_quotas: bool,
}

/// Keeps for the next start of the editor what the user chose in the panel.
pub trait AgentStore: std::fmt::Debug {
    /// The account of new threads that was saved.
    fn profile(&self) -> Option<String>;
    /// Saves the account of new threads.
    fn save_profile(&self, id: &str);
    /// What was written in a thread of the project, or in a new one for `None`.
    fn draft(&self, thread: Option<&str>) -> Draft;
    /// Saves it. An empty one is forgotten. Called often, also with what is saved already.
    fn save_draft(&self, thread: Option<&str>, draft: Draft);
}
