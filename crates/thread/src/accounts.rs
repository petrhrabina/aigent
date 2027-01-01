//! The accounts of Claude Code. One is a folder with its settings, login and conversations. A profile of the
//! user is over one of them, more profiles can be over the same one.

use std::env;
use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use claude_agent::{Claude, Settings};
use db::Database;
use parking_lot::Mutex;
use process::Environment;

use crate::choices::{Choices, KEY};
use crate::claude::{ClaudeSettings, Fault, START, within};
use crate::{Error, Profile, ProfileId};

/// The variable of Claude Code with the folder of its settings and conversations.
const CONFIG_DIR: &str = "CLAUDE_CONFIG_DIR";

/// The id of the one profile that there is when the user has written none.
const USUAL: &str = "main";

pub(crate) struct Account {
    /// What tells it from the others.
    pub folder: PathBuf,
    /// Which Claude Code to use.
    settings: Settings,
    /// Where the user can have chosen the program.
    chosen: Option<Arc<dyn settings::Files>>,
    /// One for all threads of the account. The number tells it from the one that was here before it.
    running: Mutex<(u64, Option<Claude>)>,
    choices: Mutex<Choices>,
    /// Where the choices are kept.
    database: Database,
    /// Under which name.
    key: String,
}

impl Account {
    /// Asks Claude, and starts it when it does not run. When it turns out that it has ended, another
    /// one is started and asked once more, so the call must not mind being made twice.
    pub fn call<T, F>(
        &self,
        limit: Duration,
        call: impl Fn(Claude) -> F,
    ) -> Result<T, Fault>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, claude_agent::Error>> + Send + 'static,
    {
        let (number, claude) = self.running()?;
        let answer = within(limit, call(claude));
        let Err(fault) = answer else { return answer };
        if !fault.is_end() {
            return Err(fault);
        }
        self.forget(number);
        let (number, claude) = self.running()?;
        let answer = within(limit, call(claude));
        if answer.as_ref().is_err_and(Fault::is_end) {
            self.forget(number);
        }
        answer
    }

    /// The one that runs, for whoever asks it by themselves.
    pub fn claude(&self) -> Result<Claude, Fault> {
        let (number, claude) = self.running()?;
        if !claude.has_ended() {
            return Ok(claude);
        }
        self.forget(number);
        Ok(self.running()?.1)
    }

    fn running(&self) -> Result<(u64, Claude), Fault> {
        // Whoever comes meanwhile waits for the same start.
        let mut running = self.running.lock();
        if let (number, Some(claude)) = &*running {
            return Ok((*number, claude.clone()));
        }
        let settings = Settings {
            claude_code: self.program(),
            ..self.settings.clone()
        };
        let claude = within(START, Claude::start(settings))?;
        let number = running.0 + 1;
        *running = (number, Some(claude.clone()));
        tracing::info!(number, folder = %self.folder.display(), "Claude starts");
        Ok((number, claude))
    }

    /// The program to start, `None` is the one that is found.
    fn program(&self) -> Option<PathBuf> {
        let chosen = self.chosen.as_ref().map(|it| it.now());
        let chosen = chosen.as_ref().map(|it| it.settings.claude.program.trim());
        let chosen = chosen.filter(|it| !it.is_empty()).map(PathBuf::from);
        chosen.or_else(|| self.settings.claude_code.clone())
    }

    fn forget(&self, number: u64) {
        let mut running = self.running.lock();
        if running.0 == number {
            tracing::warn!(number, "Claude has ended, the next use starts it again");
            running.1 = None;
        }
    }

    /// Lets its Claude end, which it does once the calls that it has now are answered.
    fn rest(&self) {
        // One that is just starting is for somebody.
        let ended = self.running.try_lock().and_then(|mut it| it.1.take());
        if ended.is_some() {
            tracing::info!(folder = %self.folder.display(), "nobody needs Claude there");
        }
    }

    /// What is known of the choices.
    pub fn choices(&self) -> Choices {
        self.choices.lock().clone()
    }

    /// Changes what is known of the choices, also for the next start.
    pub fn know(&self, change: impl FnOnce(&mut Choices)) {
        let mut choices = self.choices.lock();
        change(&mut choices);
        // Under the lock, so that the last write is the last state.
        if let Err(error) = choices.save(&self.database, &self.key) {
            tracing::error!(
                error = &error as &dyn std::error::Error,
                "the choices for the next threads are not saved"
            );
        }
    }
}

#[cfg(test)]
impl Account {
    /// One that is never asked.
    pub fn nowhere() -> Arc<Self> {
        let folder = tempfile::tempdir().unwrap();
        let database = Database::open(&folder.path().join("aigent.db")).unwrap();
        let environment = Environment::inherited();
        let accounts =
            Accounts::new(ClaudeSettings::default(), environment, None, database);
        accounts.over(Path::new("/nowhere"))
    }
}

/// A profile with the folder that it is over.
#[derive(Clone, Debug)]
pub(crate) struct Known {
    pub profile: Profile,
    pub folder: PathBuf,
}

/// The name of the profile for a thread over the folder: the one that the thread was made under, when it is
/// still over it, or the first one that is. A folder of no profile goes by its own name.
pub(crate) fn profile_over(
    profiles: &[Known],
    made_under: Option<&ProfileId>,
    folder: &Path,
) -> ProfileId {
    let over = || profiles.iter().filter(|it| it.folder == folder);
    let same = over().find(|it| Some(&it.profile.id) == made_under);
    let known = same.or_else(|| over().next());
    known.map_or_else(|| ProfileId::new(short(folder)), |it| it.profile.id.clone())
}

pub(crate) struct Accounts {
    settings: ClaudeSettings,
    /// Nothing starts until it is known.
    environment: Environment,
    /// Where the user can have written the profiles.
    chosen: Option<Arc<dyn settings::Files>>,
    database: Database,
    /// Those that were needed. Each starts with its first use.
    all: Mutex<Vec<Arc<Account>>>,
}

impl Accounts {
    pub fn new(
        settings: ClaudeSettings,
        environment: Environment,
        chosen: Option<Arc<dyn settings::Files>>,
        database: Database,
    ) -> Self {
        Self {
            settings,
            environment,
            chosen,
            database,
            all: Mutex::default(),
        }
    }

    /// The folder that Claude Code uses when nobody says another one, and whether a variable says so.
    fn usual(&self) -> (PathBuf, bool) {
        let given = self.settings.env.iter();
        let mut given = given.filter(|(name, _)| name == CONFIG_DIR);
        let folder = given
            .next()
            .map(|(_, value)| value.clone())
            .or_else(|| self.environment.variable(CONFIG_DIR))
            .filter(|it| !it.is_empty());
        folder.map_or_else(
            || (of_home(), false),
            |folder| (PathBuf::from(folder), true),
        )
    }

    /// The profiles in the order of the user, one at least. Waits until the environment is known.
    pub fn known(&self) -> Vec<Known> {
        let chosen = self.chosen.as_ref().map(|it| it.now());
        let written = chosen.as_ref().map(|it| &it.settings.claude.profiles);
        let written = written.into_iter().flatten().map(|it| Known {
            profile: Profile {
                id: ProfileId::new(it.name.as_str()),
                name: it.name.clone(),
            },
            folder: it.folder(),
        });
        let mut known: Vec<_> = written.collect();
        if known.is_empty() {
            let (folder, _) = self.usual();
            let profile = Profile {
                id: ProfileId::new(USUAL),
                name: short(&folder),
            };
            known.push(Known { profile, folder });
        }
        known
    }

    /// The account over the folder. Its Claude need not run.
    pub fn over(&self, folder: &Path) -> Arc<Account> {
        let mut all = self.all.lock();
        if let Some(account) = all.iter().find(|it| it.folder == folder) {
            return account.clone();
        }
        let (usual, is_told) = self.usual();
        let (mut env, mut unset) = (self.settings.env.clone(), Vec::new());
        // The usual one starts as without Aigent: where Claude Code keeps its login depends on whether the
        // variable is there.
        if folder != usual {
            env.retain(|(name, _)| name != CONFIG_DIR);
            if folder == of_home() {
                debug_assert!(is_told, "otherwise it is the usual one");
                unset.push(OsString::from(CONFIG_DIR));
            } else {
                env.push((CONFIG_DIR.into(), folder.into()));
            }
        }
        let key = if folder == usual {
            KEY.to_string()
        } else {
            format!("{KEY} {}", folder.display())
        };
        let account = Arc::new(Account {
            folder: folder.to_path_buf(),
            settings: Settings {
                claude_code: self.settings.program.clone(),
                environment: self.environment.clone(),
                env,
                unset,
            },
            chosen: self.chosen.clone(),
            running: Mutex::new((0, None)),
            choices: Mutex::new(Choices::load(&self.database, &key)),
            database: self.database.clone(),
            key,
        });
        all.push(account.clone());
        account
    }

    /// That of the first profile.
    pub fn first(&self) -> Arc<Account> {
        // There is always one.
        let known = self.known().into_iter().next();
        self.over(&known.map_or_else(|| self.usual().0, |it| it.folder))
    }

    /// That of the profile.
    pub fn of(&self, profile: &ProfileId) -> Result<Arc<Account>, Error> {
        let known = self
            .known()
            .into_iter()
            .find(|it| it.profile.id == *profile);
        let known = known.ok_or_else(|| Error::NoProfile(profile.clone()))?;
        Ok(self.over(&known.folder))
    }

    /// Ends the Claude of the accounts that are of no profile any more, but for those that `is_used`.
    pub(crate) fn let_rest(&self, is_used: impl Fn(&Path) -> bool) {
        let all = self.all.lock().clone();
        if all.is_empty() {
            return;
        }
        let known = self.known();
        for account in all {
            let has_profile = known.iter().any(|it| it.folder == account.folder);
            if !has_profile && !is_used(&account.folder) {
                account.rest();
            }
        }
    }
}

/// The folder of Claude Code of who has changed nothing.
fn of_home() -> PathBuf {
    env::home_dir().unwrap_or_default().join(".claude")
}

/// As the user would write it.
fn short(folder: &Path) -> String {
    let home = env::home_dir();
    let inner = home.and_then(|it| folder.strip_prefix(it).ok());
    match inner {
        Some(inner) => format!("~/{}", inner.display()),
        None => folder.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use crossbeam_channel::bounded;
    use futures::channel::mpsc::{UnboundedReceiver, unbounded};
    use settings::Configuration;

    use super::*;

    /// A file of the settings with this text.
    struct File(Mutex<Arc<Configuration>>);

    impl File {
        fn write(&self, text: &str) {
            let next = Configuration::default().next(Ok(text), Ok(""));
            assert_eq!(next.settings_problems, []);
            *self.0.lock() = Arc::new(next);
        }
    }

    impl settings::Files for File {
        fn now(&self) -> Arc<Configuration> {
            self.0.lock().clone()
        }

        fn changed(&self) -> UnboundedReceiver<()> {
            unbounded().1
        }

        fn set(
            &self,
            _: &str,
            _: Option<&serde_json::Value>,
        ) -> Result<(), settings::Error> {
            unreachable!("nothing is set")
        }

        fn path(&self, _: settings::File) -> Result<PathBuf, settings::Error> {
            unreachable!("nothing is opened")
        }
    }

    fn accounts(
        variable: Option<&str>,
        environment: Environment,
    ) -> (Accounts, Arc<File>, tempfile::TempDir) {
        let folder = tempfile::tempdir().unwrap();
        let database = Database::open(&folder.path().join("aigent.db")).unwrap();
        let file = Arc::new(File(Mutex::default()));
        let env = variable.map(|it| (CONFIG_DIR.into(), it.into()));
        let settings = ClaudeSettings {
            env: env.into_iter().collect(),
            ..ClaudeSettings::default()
        };
        let accounts =
            Accounts::new(settings, environment, Some(file.clone()), database);
        (accounts, file, folder)
    }

    const TWO: &str = "[[claude.profiles]]\nname = \"Ultra\"\nconfig_dir = \"~/.claude\"\n\
        [[claude.profiles]]\nname = \"Work\"\nconfig_dir = \"/opt/claude/\"\n\
        [[claude.profiles]]\nname = \"Night\"\nconfig_dir = \"/opt/claude\"\n";

    /// What is said to Claude Code about its folder.
    fn told(account: &Account) -> (Option<&str>, bool) {
        let mut env = account.settings.env.iter();
        let folder = env.find(|(name, _)| name == CONFIG_DIR);
        let folder = folder.and_then(|(_, value)| value.to_str());
        let is_unset = account.settings.unset == [CONFIG_DIR];
        (folder, is_unset)
    }

    #[test]
    fn nothing_is_known_before_the_environment() {
        let environment = Environment::unknown();
        let (accounts, _, _folder) =
            accounts(Some("/somewhere/claude"), environment.clone());
        let (sender, known) = bounded(1);
        // The variable of the settings is known without the environment, that of the user is not.
        let accounts = Accounts {
            settings: ClaudeSettings::default(),
            ..accounts
        };
        thread::spawn(move || sender.send(accounts.known().len()).unwrap());
        assert!(known.recv_timeout(Duration::from_millis(100)).is_err());
        environment.tell();
        assert_eq!(known.recv_timeout(Duration::from_secs(20)), Ok(1));
    }

    #[test]
    fn without_profiles_there_is_the_usual_one() {
        let (accounts, file, _folder) =
            accounts(Some("/somewhere/claude"), Environment::inherited());
        let known = accounts.known();
        assert_eq!(known.len(), 1);
        assert_eq!(known[0].profile.id.as_str(), USUAL);
        assert_eq!(known[0].profile.name, "/somewhere/claude");
        let usual = accounts.first();
        assert_eq!(told(&usual), (Some("/somewhere/claude"), false));

        // A profile over the same folder is the same account.
        file.write(
            "[[claude.profiles]]\nname = \"A\"\nconfig_dir = \"/somewhere/claude\"\n",
        );
        assert!(Arc::ptr_eq(&accounts.first(), &usual));
        assert!(accounts.of(&ProfileId::new(USUAL)).is_err());
    }

    #[test]
    fn each_folder_is_one_account() {
        let usual = of_home();
        let usual = usual.to_str().unwrap();
        // As if nobody has said another one, whatever the tests run with.
        let (accounts, file, _folder) =
            accounts(Some(usual), Environment::inherited());
        file.write(TWO);
        let of = |name: &str| accounts.of(&ProfileId::new(name)).unwrap();
        assert_eq!(told(&of("Ultra")), (Some(usual), false), "as it is usual");
        assert_eq!(told(&of("Work")), (Some("/opt/claude/"), false));
        assert!(Arc::ptr_eq(&of("Work"), &of("Night")));
        assert!(!Arc::ptr_eq(&of("Work"), &of("Ultra")));
        assert!(Arc::ptr_eq(&accounts.first(), &of("Ultra")));

        let known = accounts.known();
        let over = |name: &str, folder: &str| {
            let name = ProfileId::new(name);
            profile_over(&known, Some(&name), Path::new(folder)).to_string()
        };
        assert_eq!(over("Night", "/opt/claude"), "Night");
        // It was renamed, or it is over another folder now.
        assert_eq!(over("Old", "/opt/claude"), "Work");
        assert_eq!(over("Ultra", "/opt/claude"), "Work");
        assert_eq!(over("Ultra", "/opt/old"), "/opt/old");
    }

    /// The login of `~/.claude` is where Claude Code looks without the variable.
    #[test]
    fn the_folder_of_who_has_changed_nothing_goes_without_the_variable() {
        let (accounts, file, _folder) =
            accounts(Some("/somewhere/claude"), Environment::inherited());
        file.write(TWO);
        let ultra = accounts.of(&ProfileId::new("Ultra")).unwrap();
        assert_eq!(told(&ultra), (None, true));
    }
}
