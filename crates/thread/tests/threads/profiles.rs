//! Threads under more profiles, each over a folder of Claude Code of its own.

use std::sync::Arc;

use settings::{Files as _, LocalFiles, Places};

use super::*;

/// The folders `ultra`, `work` and so on next to each other, and the file with the profiles.
struct Profiles {
    world: World,
    root: PathBuf,
    files: LocalFiles,
}

impl Profiles {
    fn new() -> Self {
        let world = World::new();
        let root = world.folder.path().canonicalize().unwrap();
        let places = Places {
            settings: root.join("settings.toml"),
            keys: root.join("keymap.toml"),
        };
        let files = LocalFiles::new(places);
        Self { world, root, files }
    }

    /// Writes them with their folders, and waits until they are read.
    fn write(&self, profiles: &[(&str, &str)]) {
        let profiles = profiles.iter().map(|(name, folder)| {
            let folder = self.root.join(folder);
            let folder = folder.display();
            format!(
                "[[claude.profiles]]\nname = '{name}'\nconfig_dir = '{folder}'\n"
            )
        });
        let text = profiles.collect::<String>();
        fs::write(self.root.join("settings.toml"), &text).unwrap();
        let wanted = settings::Configuration::default().next(Ok(&text), Ok(""));
        assert_eq!(wanted.settings_problems, []);
        until(
            || self.files.now().settings == wanted.settings,
            || "the settings were not read",
        );
    }

    fn stored(&self, folder: &str) -> Stored {
        Stored::new(self.root.join(folder))
    }

    fn open(&self) -> Test {
        let path = self.root.join("aigent.db");
        let chosen: Arc<dyn settings::Files> = Arc::new(self.files.clone());
        let settings = ClaudeSettings {
            // None of what it says is of the person who runs the test.
            idle: Duration::from_millis(50),
            ..self.world.settings()
        };
        let environment = Environment::inherited();
        let home = Home::open_over(&path, environment, settings, Some(chosen), None);
        self.world.open_home(home)
    }
}

impl Test {
    fn create_in(&self, profile: &str) -> ThreadId {
        let (talks, profile) = (&self.home.talks, ProfileId::new(profile));
        let thread = talks.add(&self.workspace, &profile, None).unwrap();
        assert_eq!(thread.profile, profile);
        talks.watch(Some(&thread.id));
        thread.id
    }

    /// The titles and the profiles in the list, by the titles.
    fn listed(&self) -> Vec<(String, String)> {
        let threads = self.list().into_iter();
        let mut listed: Vec<_> = threads
            .map(|it| (it.title, it.profile.to_string()))
            .collect();
        listed.sort();
        listed
    }
}

fn one(text: &str) -> [Said<'_>; 2] {
    [Said::User(text), Said::Claude("Done")]
}

fn is_running(pid: &str) -> bool {
    let asked = Environment::inherited()
        .command("kill")
        .args(["-0", pid])
        .output();
    asked.unwrap().status.success()
}

#[test]
fn each_thread_runs_with_the_folder_of_its_profile() {
    let profiles = Profiles::new();
    profiles.write(&[("Ultra", "ultra"), ("Work", "work")]);
    let test = profiles.open();
    let names: Vec<_> = test.home.talks.profiles().unwrap();
    let names: Vec<_> = names.iter().map(|it| it.name.as_str()).collect();
    assert_eq!(names, ["Ultra", "Work"]);
    let of = ["Ultra", "Work"].map(|it| test.create_in(it));
    assert_ne!(of[0], of[1]);
    for (id, folder) in of.iter().zip(["ultra", "work"]) {
        test.ask(id, "env CLAUDE_CONFIG_DIR");
        let folder = profiles.root.join(folder);
        assert_eq!(test.said(id)[1], format!("claude: {}", folder.display()));
    }
    let unknown = ProfileId::new("Nobody");
    let refused = test.home.talks.add(&test.workspace, &unknown, None);
    let error = refusal(refused.map(|_| ()));
    assert!(error.to_string().contains("Nobody"), "{error}");
    // Workflows are of the first one. Its Claude is the one that runs already.
    let claude = test.home.talks.claude()().unwrap();
    drop(claude);
}

#[test]
fn threads_of_all_profiles_are_in_one_list_also_after_their_profile() {
    let profiles = Profiles::new();
    let cwd = profiles.world.cwd();
    let (ultra, work) = (profiles.stored("ultra"), profiles.stored("work"));
    ultra.store(&cwd, &uuid(1), &one("In ultra"), Duration::ZERO);
    work.store(&cwd, &uuid(2), &one("In work"), Duration::ZERO);
    profiles.write(&[("Ultra", "ultra"), ("Work", "work")]);
    let test = profiles.open();
    let listed = |ultra: &str, work: &str| {
        let pair = |title: &str, of: &str| (title.to_string(), of.to_string());
        vec![pair("In ultra", ultra), pair("In work", work)]
    };
    assert_eq!(test.listed(), listed("Ultra", "Work"));
    // Each is read from its own folder.
    let id = ThreadId::new(uuid(2));
    assert_eq!(test.said(&id)[0], "user: In work");
    test.home.talks.keep_draft(&id, "And then").unwrap();

    // A profile that is called another way is over the same threads, and so it is after a restart.
    profiles.write(&[("Ultra", "ultra"), ("Day", "work")]);
    assert_eq!(test.listed(), listed("Ultra", "Day"));
    drop(test);
    // Without its profile only what is known of the thread leads to the folder.
    profiles.write(&[("Ultra", "ultra")]);
    let test = profiles.open();
    let folder = profiles.root.join("work").display().to_string();
    assert_eq!(test.listed(), listed("Ultra", &folder));
    assert_eq!(test.said(&id)[0], "user: In work");
    assert_eq!(test.detail(&id).draft, "And then");
    // It is the profile that it was made under again.
    profiles.write(&[("Ultra", "ultra"), ("Night", "work"), ("Work", "work")]);
    assert_eq!(test.listed(), listed("Ultra", "Work"));
}

#[test]
fn a_conversation_that_two_folders_share_is_one_thread() {
    let profiles = Profiles::new();
    let cwd = profiles.world.cwd();
    let ultra = profiles.stored("ultra");
    for number in [1, 2] {
        let title = format!("Shared {number}");
        ultra.store(&cwd, &uuid(number), &one(&title), Duration::ZERO);
    }
    profiles.stored("work");
    let [of_ultra, of_work] =
        ["ultra", "work"].map(|it| profiles.root.join(it).join("projects"));
    fs::symlink(of_ultra, of_work).unwrap();
    profiles.write(&[("Ultra", "ultra"), ("Work", "work")]);
    let listed = |first: &str, second: &str| {
        let pair = |title: &str, of: &str| (title.to_string(), of.to_string());
        vec![pair("Shared 1", first), pair("Shared 2", second)]
    };
    let test = profiles.open();
    assert_eq!(test.listed(), listed("Ultra", "Ultra"));

    // What is known of a thread says whose it is.
    let id = ThreadId::new(uuid(2));
    test.home.talks.keep_draft(&id, "And then").unwrap();
    let folder = profiles.root.join("work").display().to_string();
    let sql = "UPDATE thread_meta SET profile = 'Work', config_dir = ?1";
    let changed = test
        .home
        .database
        .write(move |it| Ok::<_, db::Error>(it.execute(sql, [folder])?));
    assert_eq!(changed.unwrap(), 1);
    drop(test);
    let test = profiles.open();
    assert_eq!(test.listed(), listed("Ultra", "Work"));
    test.ask(&id, "env CLAUDE_CONFIG_DIR");
    let folder = profiles.root.join("work").display().to_string();
    let said = test.said(&id);
    assert!(said.contains(&format!("claude: {folder}")), "{said:?}");
}

#[test]
fn a_change_of_the_profiles_breaks_no_session_and_ends_what_nobody_needs() {
    let profiles = Profiles::new();
    profiles.write(&[("Ultra", "ultra"), ("Work", "work")]);
    let test = profiles.open();
    let (stays, goes) = (test.create_in("Ultra"), test.create_in("Work"));
    let processes = [&stays, &goes].map(|id| {
        test.home.talks.watch(Some(id));
        test.ask(id, "echo one");
        parent_of(*profiles.world.claude.starts().last().unwrap())
    });
    assert_ne!(processes[0], processes[1], "each account has its own");

    // The one in sight has no profile any more, and goes on.
    profiles.write(&[("Ultra", "ultra"), ("New", "new")]);
    let offered = test.home.talks.profiles().unwrap();
    assert_eq!(offered[1].name, "New");
    test.ask(&goes, "echo two");
    assert!(test.said(&goes).contains(&"claude: two".to_string()));
    assert!(is_running(&processes[1]));
    let new = test.create_in("New");
    // Nobody looks at it now, and then nobody needs its account.
    until(
        || !is_running(&processes[1]),
        || "the Claude of the folder without a profile still runs",
    );
    assert!(is_running(&processes[0]), "it has its profile");
    test.ask(&new, "env CLAUDE_CONFIG_DIR");
    assert!(test.said(&new)[1].ends_with("/new"));
}

#[test]
fn a_folder_that_cannot_be_read_does_not_hide_the_threads_of_the_others() {
    let profiles = Profiles::new();
    let cwd = profiles.world.cwd();
    for (number, folder) in [(1, "ultra"), (2, "work")] {
        let stored = profiles.stored(folder);
        let title = format!("In {folder}");
        stored.store(&cwd, &uuid(number), &one(&title), Duration::ZERO);
    }
    profiles.write(&[("Ultra", "ultra"), ("Work", "work")]);
    let test = profiles.open();
    assert_eq!(test.list().len(), 2);
    let id = ThreadId::new(uuid(2));
    test.home.talks.keep_draft(&id, "And then").unwrap();
    drop(test);

    // The system starts no program with such a folder.
    let ultra = profiles.root.join("ultra").display().to_string();
    let broken = "/broken\0";
    let written = format!(
        "[[claude.profiles]]\nname = 'Ultra'\nconfig_dir = '{ultra}'\n\
         [[claude.profiles]]\nname = 'Work'\nconfig_dir = \"/broken\\u0000\"\n"
    );
    fs::write(profiles.root.join("settings.toml"), written).unwrap();
    let wanted = |it: &settings::Profile| it.folder() == Path::new(broken);
    until(
        || {
            profiles
                .files
                .now()
                .settings
                .claude
                .profiles
                .iter()
                .any(wanted)
        },
        || "the settings were not read",
    );
    let test = profiles.open();
    let sql = "UPDATE thread_meta SET config_dir = ?1";
    let changed = test
        .home
        .database
        .write(move |it| Ok::<_, db::Error>(it.execute(sql, [broken])?));
    assert_eq!(changed.unwrap(), 1);
    let listing = test.home.talks.threads(&test.workspace).unwrap();
    let titles: Vec<_> = listing.items.iter().map(|it| &*it.title).collect();
    assert_eq!(titles, ["In ultra"]);
    let problems: Vec<_> =
        listing.problems.iter().map(ToString::to_string).collect();
    assert_eq!(
        problems,
        ["The threads of the profile Work cannot be loaded"]
    );

    // What was written to a thread there waits until it can be read.
    drop(test);
    profiles.write(&[("Ultra", "ultra"), ("Work", "work")]);
    let test = profiles.open();
    assert_eq!(test.list().len(), 2);
    assert_eq!(test.detail(&id).draft, "And then");
}
