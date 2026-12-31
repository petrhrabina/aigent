//! What is installed, turned off and removed, for all folders and after a restart, with plugins from a
//! made-up repository.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedReceiver;
use lsp::{Said, Sayer, ServersOfFolder, ServersRpc, VoltID};
use paths::Directory;
use plugin::{
    Error, ListSource, LocalPlugins, News, Plugin, PluginState, Store,
    catalog::PluginCatalog,
    test_support::{Repository, archive, hold_back, is_alone, volt, write_volt},
};
use process::Environment;
use tar::EntryType::{Link, Regular, Symlink};

/// The home of the application, a repository, and folders with code.
struct World {
    root: tempfile::TempDir,
    list: Repository,
    plugins: LocalPlugins,
    news: UnboundedReceiver<News>,
}

/// A folder whose files are opened.
struct Folder {
    path: PathBuf,
    servers: ServersRpc,
    sayer: Sayer,
}

fn id(name: &str) -> VoltID {
    VoltID {
        author: "test".to_string(),
        name: name.to_string(),
    }
}

fn source(root: &Path) -> PathBuf {
    root.join("source")
}

/// As the application does it with each start.
fn start(root: &Path) -> LocalPlugins {
    let plugins = LocalPlugins::default();
    let source = source(root);
    plugins.install_from(move || Some(source.clone()));
    plugins
}

impl World {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        Directory::set_home(&root.path().join("home")).unwrap();
        let list = Repository::new(&source(root.path()));
        let plugins = start(root.path());
        let news = plugins.news();
        Self {
            root,
            list,
            plugins,
            news,
        }
    }

    /// Everything else ends with the application.
    fn restart(&mut self) {
        self.plugins = start(self.root.path());
        self.news = self.plugins.news();
    }

    fn folder(&self, name: &str) -> Folder {
        let path = self.root.path().join(name);
        fs::create_dir_all(&path).unwrap();
        let sayer = Sayer::new();
        let servers = ServersRpc::new(sayer.clone(), Environment::inherited());
        let catalog = PluginCatalog::new(
            Some(path.clone()),
            self.plugins.clone(),
            servers.clone(),
        );
        let mut all = ServersOfFolder::new(servers.clone(), Box::new(catalog));
        thread::spawn(move || all.mainloop());
        Folder {
            path,
            servers,
            sayer,
        }
    }

    fn plugin(&self, name: &str) -> Option<Plugin> {
        let mut all = self.plugins.list().plugins.into_iter();
        all.find(|it| it.id == id(name))
    }

    /// The version that the plugin can be updated to.
    fn update(&self, name: &str) -> Option<String> {
        self.plugin(name).unwrap().update
    }

    fn state(&self, name: &str) -> Option<PluginState> {
        self.plugin(name).map(|it| it.state)
    }

    fn wait_for(&self, name: &str, state: &PluginState) {
        let started = Instant::now();
        while self.state(name).as_ref() != Some(state) {
            let now = self.state(name);
            assert!(started.elapsed() < LONG, "{name} is {now:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// The failures of what was installed by itself, those that come within a second too.
    fn failures(&mut self) -> Vec<Error> {
        thread::sleep(Duration::from_secs(1));
        let news = std::iter::from_fn(|| self.news.try_recv().ok());
        let failures = news.filter_map(|it| match it {
            News::Failed(error) => Some(error),
            News::Changed => None,
        });
        failures.collect()
    }
}

/// The names in the folder of plugins but those of our own files.
fn on_disk() -> Vec<String> {
    let plugins = Directory::plugins_directory().unwrap();
    let names = plugins.read_dir().unwrap().map(|it| {
        let name = it.unwrap().file_name();
        name.into_string().unwrap()
    });
    let own = [".choice.json", ".compiled"];
    let mut names: Vec<_> = names.filter(|it| !own.contains(&it.as_str())).collect();
    names.sort();
    names
}

const LONG: Duration = Duration::from_secs(60);

impl Folder {
    fn open(&self, name: &str) {
        let path = self.path.join(name);
        self.servers.did_open_document(1, &path, &"".into(), 0);
    }

    /// What the user is told of a plugin that does not run, and what the plugins say, until nothing
    /// comes for this long.
    fn told_until_rest(&self, rest: Duration) -> (Vec<String>, Vec<String>) {
        let (mut failed, mut said) = (Vec::new(), Vec::new());
        while let Ok(told) = self.sayer.rx().recv_timeout(rest) {
            match told {
                Said::ServerFailed { name, why } => {
                    failed.push(format!("{name}: {why}"));
                }
                Said::MessageSent { message, .. } => said.push(message.message),
                _ => {}
            }
        }
        (failed, said)
    }

    /// How many times a plugin has started.
    fn starts(&self) -> usize {
        let (_, said) = self.told_until_rest(Duration::from_secs(2));
        said.iter().filter(|it| *it == "message 1").count()
    }
}

#[test]
fn a_plugin_is_installed_and_started_for_an_opened_file() {
    if !is_alone("a_plugin_is_installed_and_started_for_an_opened_file") {
        return;
    }
    let mut world = World::new();
    world.list.add_volt("rust", &["rust"], "", &volt(""));
    world.list.add_volt("toml", &["toml"], "", &volt(""));
    let (one, two) = (world.folder("one"), world.folder("two"));
    assert_eq!(world.state("rust"), Some(PluginState::NotInstalled));
    one.open("notes.txt");
    assert_eq!(one.starts(), 0);
    assert_eq!(on_disk(), Vec::<String>::new());

    one.open("a.rs");
    world.wait_for("rust", &PluginState::Running);
    assert_eq!(one.starts(), 1);
    assert_eq!(on_disk(), ["test.rust"]);
    assert_eq!(world.state("toml"), Some(PluginState::NotInstalled));
    // It is there for the other folder too, and is not installed again.
    two.open("b.rs");
    assert_eq!((one.starts(), two.starts()), (0, 1));
    assert!(world.failures().is_empty());
}

#[test]
fn an_archive_with_another_checksum_is_not_unpacked_and_is_told_once() {
    if !is_alone("an_archive_with_another_checksum_is_not_unpacked_and_is_told_once")
    {
        return;
    }
    let mut world = World::new();
    let archive = world.list.add_volt("rust", &["rust"], "", &volt(""));
    let mut bytes = fs::read(&archive).unwrap();
    bytes.push(0);
    fs::write(&archive, bytes).unwrap();
    let folder = world.folder("one");
    folder.open("a.rs");
    folder.open("b.rs");
    let failures = world.failures();
    assert!(
        matches!(&failures[..], [Error::WrongChecksum(name)] if name == "test.rust"),
        "{failures:?}"
    );
    assert_eq!(folder.starts(), 0);
    assert_eq!(on_disk(), Vec::<String>::new());
    assert_eq!(world.state("rust"), Some(PluginState::NotInstalled));
}

#[test]
fn a_list_that_cannot_be_read_is_told_once() {
    if !is_alone("a_list_that_cannot_be_read_is_told_once") {
        return;
    }
    let mut world = World::new();
    let index = source(world.root.path()).join("index.toml");
    // The folder of a plugin is made of the names.
    fs::write(
        index,
        "[[plugin]]\nauthor = \"..\"\nname = \"/a\"\nversion = \"1\"\n\
         languages = [\"rust\"]\narchive = \"a\"\nsha256 = \"\"\n",
    )
    .unwrap();
    let folder = world.folder("one");
    folder.open("a.rs");
    folder.open("a.toml");
    let failures = world.failures();
    assert!(
        matches!(&failures[..], [Error::NoIndex { .. }]),
        "{failures:?}"
    );
}

/// As after `git pull` in the repository.
#[test]
fn a_changed_list_holds_from_the_next_opened_file() {
    if !is_alone("a_changed_list_holds_from_the_next_opened_file") {
        return;
    }
    let mut world = World::new();
    let folder = world.folder("one");
    folder.open("a.rs");
    assert!(world.failures().is_empty());
    assert_eq!(on_disk(), Vec::<String>::new());
    world.list.add_volt("rust", &["rust"], "", &volt(""));
    folder.open("b.rs");
    world.wait_for("rust", &PluginState::Running);

    // Of a list that is broken now the user hears once again, however many files come.
    let index = source(world.root.path()).join("index.toml");
    fs::write(&index, "[[plugin]]\n").unwrap();
    folder.open("a.toml");
    folder.open("a.json");
    let failures = world.failures();
    assert!(
        matches!(&failures[..], [Error::NoIndex { .. }]),
        "{failures:?}"
    );
}

#[test]
fn an_update_is_offered_by_the_version_and_by_the_checksum() {
    if !is_alone("an_update_is_offered_by_the_version_and_by_the_checksum") {
        return;
    }
    let mut world = World::new();
    let made = |world: &mut World, version: &str, wat: &str| {
        world.list = Repository::new(&source(world.root.path()));
        let folder = tempfile::tempdir().unwrap();
        write_volt(folder.path(), "rust", &["rust"], wat);
        let about = folder.path().join("volt.toml");
        let text = fs::read_to_string(&about).unwrap();
        fs::write(&about, text.replace("0.1.0", version)).unwrap();
        let archive = plugin::test_support::archive(folder.path());
        world.list.add("rust", version, &["rust"], "", &archive);
    };
    let install = |world: &World| world.plugins.install(&id("rust")).unwrap();
    made(&mut world, "0.1.0", &volt(""));
    assert_eq!(world.update("rust"), None, "it is not installed");
    install(&world);
    assert_eq!(world.update("rust"), None);
    world.restart();
    assert_eq!(world.update("rust"), None, "it is known after a restart");

    // Another build of the same version.
    made(&mut world, "0.1.0", &volt("(nop)"));
    assert_eq!(world.update("rust").as_deref(), Some("0.1.0"));
    // It does not come by itself.
    let folder = world.folder("one");
    folder.open("a.rs");
    world.wait_for("rust", &PluginState::Running);
    assert!(world.failures().is_empty());
    assert_eq!(world.update("rust").as_deref(), Some("0.1.0"));
    install(&world);
    assert_eq!(world.update("rust"), None);

    made(&mut world, "0.2.0", &volt("(nop)"));
    assert_eq!(world.update("rust").as_deref(), Some("0.2.0"));
    install(&world);
    let plugin = world.plugin("rust").unwrap();
    assert_eq!((plugin.version.as_str(), plugin.update), ("0.2.0", None));

    // Nobody knows what it is from.
    world.plugins.remove(&id("rust")).unwrap();
    let place = Directory::plugins_directory().unwrap().join("test.rust");
    fs::create_dir(&place).unwrap();
    write_volt(&place, "rust", &["rust"], &volt(""));
    made(&mut world, "0.1.0", &volt(""));
    world.restart();
    assert_eq!(world.update("rust").as_deref(), Some("0.1.0"));
}

#[test]
fn it_is_said_why_there_is_nothing_to_install() {
    if !is_alone("it_is_said_why_there_is_nothing_to_install") {
        return;
    }
    let world = World::new();
    let list = world.plugins.list();
    assert_eq!((list.plugins, list.source), (Vec::new(), ListSource::Read));
    fs::remove_file(source(world.root.path()).join("index.toml")).unwrap();
    let source = world.plugins.list().source;
    let ListSource::Unreadable(why) = &source else {
        panic!("{source:?}");
    };
    assert!(why.contains("index.toml cannot be read"), "{why}");
    world.plugins.install_from(|| None);
    assert_eq!(world.plugins.list().source, ListSource::NoFolder);
}

/// One entry of an archive, by a path that `tar` itself would not write.
fn entry(kind: tar::EntryType, path: &str, link: Option<&str>) -> Vec<u8> {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(kind);
    let name = &mut header.as_gnu_mut().unwrap().name;
    name[..path.len()].copy_from_slice(path.as_bytes());
    if let Some(link) = link {
        header.as_gnu_mut().unwrap().linkname[..link.len()]
            .copy_from_slice(link.as_bytes());
    }
    let text: &[u8] = if kind.is_file() { b"out" } else { b"" };
    header.set_size(text.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    let mut bytes = header.as_bytes().to_vec();
    bytes.extend(text);
    bytes.resize(bytes.len().next_multiple_of(512), 0);
    bytes
}

#[test]
fn nothing_of_an_archive_gets_out_of_its_folder() {
    if !is_alone("nothing_of_an_archive_gets_out_of_its_folder") {
        return;
    }
    let mut world = World::new();
    let outside = world.root.path().join("outside");
    let absolute = outside.to_str().unwrap().to_string();
    let good = tempfile::tempdir().unwrap();
    write_volt(good.path(), "rust", &["rust"], &volt(""));
    let good =
        zstd::decode_all(plugin::test_support::archive(good.path()).as_slice())
            .unwrap();
    let cases = [
        vec![entry(Regular, "../../outside", None)],
        vec![entry(Regular, "a/../../../outside", None)],
        vec![entry(Regular, &absolute, None)],
        vec![entry(Symlink, "link", Some(&absolute))],
        vec![entry(Symlink, "link", Some("../../../source"))],
        // Written through a link that was made before it.
        vec![
            entry(Symlink, "link", Some("../..")),
            entry(Regular, "link/outside", None),
        ],
        // Each of them alone would stay inside.
        vec![
            entry(Symlink, "a", Some(".")),
            entry(Symlink, "a/b", Some("..")),
        ],
        vec![entry(Link, "link", Some("../../../source/index.toml"))],
    ];
    for (number, entries) in cases.into_iter().enumerate() {
        world.list = Repository::new(&source(world.root.path()));
        let archive = [entries.concat(), good.clone()].concat();
        let archive = zstd::encode_all(archive.as_slice(), 1).unwrap();
        world.list.add("rust", "0.1.0", &["rust"], "", &archive);
        let refused = world.plugins.install(&id("rust")).unwrap_err();
        assert!(
            matches!(refused, Error::NotInstalled { .. }),
            "{number}: {refused}"
        );
        assert!(!outside.exists(), "{number}");
        assert_eq!(on_disk(), Vec::<String>::new(), "{number}");
    }
    // A link inside is no reason to refuse it.
    world.list = Repository::new(&source(world.root.path()));
    let archive = [entry(Symlink, "link", Some("volt.toml")), good].concat();
    let archive = zstd::encode_all(archive.as_slice(), 1).unwrap();
    world.list.add("rust", "0.1.0", &["rust"], "", &archive);
    world.plugins.install(&id("rust")).unwrap();
    assert_eq!(on_disk(), ["test.rust"]);
}

/// Has a plugin of an older build, `test.old`, for Rust. Gives the archive of `test.new`, which is in place of
/// it.
fn with_an_old_one(world: &mut World) -> PathBuf {
    let place = Directory::plugins_directory().unwrap().join("test.old");
    fs::create_dir(&place).unwrap();
    write_volt(&place, "old", &["rust"], &volt(""));
    let replaces = "replaces = \"test.old\"";
    world.list.add_volt("new", &["rust"], replaces, &volt(""))
}

#[test]
fn a_plugin_ends_and_goes_when_another_comes_in_its_place() {
    if !is_alone("a_plugin_ends_and_goes_when_another_comes_in_its_place") {
        return;
    }
    let mut world = World::new();
    with_an_old_one(&mut world);
    let folder = world.folder("one");
    folder.open("a.rs");
    world.wait_for("new", &PluginState::Running);
    assert_eq!(world.state("old"), None);
    assert_eq!(on_disk(), ["test.new"]);
    assert!(world.failures().is_empty());
}

/// It would run beside the new one again after the next start.
#[test]
fn a_replaced_plugin_that_cannot_be_removed_is_turned_off() {
    if !is_alone("a_replaced_plugin_that_cannot_be_removed_is_turned_off") {
        return;
    }
    let mut world = World::new();
    with_an_old_one(&mut world);
    // The place where somebody works on it is not ours to remove.
    let plugins = Directory::plugins_directory().unwrap();
    let own = world.root.path().join("own");
    fs::rename(plugins.join("test.old"), &own).unwrap();
    world.plugins = LocalPlugins::new(vec![own.clone()]);
    let source = source(world.root.path());
    world.plugins.install_from(move || Some(source.clone()));
    let refused = world.plugins.install(&id("new")).unwrap_err();
    assert!(matches!(refused, Error::NotRemoved { .. }), "{refused}");
    let folder = world.folder("one");
    folder.open("a.rs");
    world.wait_for("new", &PluginState::Running);
    assert_eq!(world.state("old"), Some(PluginState::Off));
    assert!(own.join("volt.toml").exists());
}

#[test]
fn a_plugin_that_the_user_does_not_want_does_not_come_by_itself() {
    if !is_alone("a_plugin_that_the_user_does_not_want_does_not_come_by_itself") {
        return;
    }
    let mut world = World::new();
    world.list.add_volt("rust", &["rust"], "", &volt(""));
    world.list.add_volt("toml", &["toml"], "", &volt(""));
    let open_both = |world: &World| {
        let folder = world.folder("one");
        folder.open("a.rs");
        folder.open("a.toml");
        folder
    };
    open_both(&world);
    world.wait_for("rust", &PluginState::Running);
    world.wait_for("toml", &PluginState::Running);
    world.plugins.remove(&id("rust")).unwrap();
    world.plugins.turn_off(&id("toml")).unwrap();
    for _ in 0..2 {
        let folder = open_both(&world);
        assert_eq!(folder.starts(), 0);
        assert_eq!(world.state("rust"), Some(PluginState::NotInstalled));
        assert_eq!(world.state("toml"), Some(PluginState::Off));
        assert_eq!(on_disk(), ["test.toml"]);
        world.restart();
    }
    // The user wants them again.
    let folder = open_both(&world);
    world.plugins.install(&id("rust")).unwrap();
    world.plugins.turn_on(&id("toml")).unwrap();
    world.wait_for("rust", &PluginState::Running);
    world.wait_for("toml", &PluginState::Running);
    assert_eq!(folder.starts(), 2);
}

/// The one that is here can have come by hand, and the list has a newer one that is for more.
#[test]
fn a_plugin_comes_only_for_a_language_that_none_is_for() {
    if !is_alone("a_plugin_comes_only_for_a_language_that_none_is_for") {
        return;
    }
    let mut world = World::new();
    let plugins = Directory::plugins_directory().unwrap();
    for (name, language) in [("own", "toml"), ("web", "css")] {
        let place = plugins.join(format!("test.{name}"));
        fs::create_dir(&place).unwrap();
        write_volt(&place, name, &[language], &volt(""));
    }
    world.list.add_volt("toml", &["toml"], "", &volt(""));
    world
        .list
        .add_volt("web", &["css", "html"], "", &volt("(nop)"));
    world.list.add_volt("rust", &["rust"], "", &volt(""));
    assert_eq!(world.plugin("own").unwrap().languages, ["toml"]);
    let folder = world.folder("one");
    folder.open("a.toml");
    folder.open("a.html");
    world.wait_for("own", &PluginState::Running);
    folder.open("a.rs");
    world.wait_for("rust", &PluginState::Running);
    assert!(world.failures().is_empty());
    assert_eq!(on_disk(), ["test.own", "test.rust", "test.web"]);
    assert_eq!(world.plugin("web").unwrap().languages, ["css"]);
}

/// The new one is the same for the user.
#[test]
fn a_plugin_does_not_come_in_place_of_one_that_was_removed() {
    if !is_alone("a_plugin_does_not_come_in_place_of_one_that_was_removed") {
        return;
    }
    let mut world = World::new();
    with_an_old_one(&mut world);
    world.plugins.remove(&id("old")).unwrap();
    let folder = world.folder("one");
    folder.open("a.rs");
    assert_eq!(folder.starts(), 0);
    assert_eq!(on_disk(), Vec::<String>::new());
}

/// Installs in the background, from an archive that comes whole only after `go_on`.
fn install_held(
    world: &World,
    name: &str,
    archive: &Path,
    go_on: impl FnOnce() + Send + 'static,
) -> thread::JoinHandle<Result<(), Error>> {
    let (begun, has_begun) = std::sync::mpsc::channel();
    hold_back(archive, move || {
        begun.send(()).unwrap();
        go_on();
    });
    let (plugins, id) = (world.plugins.clone(), id(name));
    let install = thread::spawn(move || plugins.install(&id));
    has_begun.recv_timeout(LONG).unwrap();
    install
}

#[test]
fn a_plugin_stays_when_the_one_in_its_place_cannot_be_put_there() {
    if !is_alone("a_plugin_stays_when_the_one_in_its_place_cannot_be_put_there") {
        return;
    }
    let allow = |mode: u32| {
        let plugins = Directory::plugins_directory().unwrap();
        fs::set_permissions(plugins, Permissions::from_mode(mode)).unwrap();
    };
    let mut world = World::new();
    let new = with_an_old_one(&mut world);
    // Nothing comes into the folder any more, once the new one is on its way.
    let install = install_held(&world, "new", &new, move || allow(0o555));
    let refused = install.join().unwrap().unwrap_err();
    allow(0o755);
    assert!(matches!(refused, Error::NotInstalled { .. }), "{refused}");
    assert_eq!(world.state("old"), Some(PluginState::Sleeping));
    let old = Directory::plugins_directory().unwrap().join("test.old");
    assert!(old.join("volt.toml").exists());
}

#[test]
fn of_two_installs_at_once_the_later_one_holds() {
    if !is_alone("of_two_installs_at_once_the_later_one_holds") {
        return;
    }
    let mut world = World::new();
    let installs = ["0.2.0", "0.3.0"].map(|version| {
        world.list = Repository::new(&source(world.root.path()));
        let folder = tempfile::tempdir().unwrap();
        write_volt(folder.path(), "rust", &["rust"], &volt(""));
        let about = folder.path().join("volt.toml");
        let text = fs::read_to_string(&about).unwrap();
        fs::write(&about, text.replace("0.1.0", version)).unwrap();
        let archive = archive(folder.path());
        let archive = world.list.add("rust", version, &["rust"], "", &archive);
        let (go_on, waits) = std::sync::mpsc::channel::<()>();
        let install = install_held(&world, "rust", &archive, move || {
            waits.recv_timeout(LONG).unwrap();
        });
        (install, go_on)
    });
    for (install, go_on) in installs {
        go_on.send(()).unwrap();
        install.join().unwrap().unwrap();
    }
    let plugin = world.plugin("rust").unwrap();
    assert_eq!(plugin.version, "0.3.0");
    assert_eq!(plugin.state, PluginState::Sleeping);
}

/// The new one is the same for the user.
#[test]
fn a_plugin_does_not_come_in_place_of_one_that_is_turned_off() {
    if !is_alone("a_plugin_does_not_come_in_place_of_one_that_is_turned_off") {
        return;
    }
    let mut world = World::new();
    with_an_old_one(&mut world);
    world.plugins.turn_off(&id("old")).unwrap();
    let folder = world.folder("one");
    folder.open("a.rs");
    assert_eq!(folder.starts(), 0);
    assert_eq!(on_disk(), ["test.old"]);
}

#[test]
fn a_change_holds_in_all_folders() {
    if !is_alone("a_change_holds_in_all_folders") {
        return;
    }
    let mut world = World::new();
    world.list.add_volt("rust", &["rust"], "", &volt(""));
    world.plugins.install(&id("rust")).unwrap();
    assert_eq!(world.state("rust"), Some(PluginState::Sleeping));
    let folders = ["one", "two"].map(|name| world.folder(name));
    let starts = || folders.each_ref().map(Folder::starts);
    for folder in &folders {
        folder.open("a.rs");
    }
    assert_eq!(starts(), [1, 1]);
    world.plugins.turn_off(&id("rust")).unwrap();
    assert_eq!(world.state("rust"), Some(PluginState::Off));
    for folder in &folders {
        folder.open("b.rs");
    }
    assert_eq!(starts(), [0, 0]);
    world.plugins.turn_on(&id("rust")).unwrap();
    assert_eq!(starts(), [1, 1]);
    world.plugins.restart(&id("rust")).unwrap();
    assert_eq!(starts(), [1, 1]);
    world.plugins.remove(&id("rust")).unwrap();
    assert_eq!(on_disk(), Vec::<String>::new());
    let unknown = world.plugins.turn_on(&id("rust")).unwrap_err();
    assert!(matches!(unknown, Error::Unknown(_)), "{unknown}");
}

#[test]
fn a_plugin_that_does_not_start_is_told_once_for_all_folders() {
    if !is_alone("a_plugin_that_does_not_start_is_told_once_for_all_folders") {
        return;
    }
    let mut world = World::new();
    let broken = "(module (import \"lapce\" \"no_such\" (func)))";
    world.list.add_volt("rust", &["rust"], "", broken);
    let folders = ["one", "two"].map(|name| world.folder(name));
    let failures = || {
        let rest = Duration::from_secs(2);
        let told = folders.each_ref().map(|it| it.told_until_rest(rest).0);
        told.concat()
    };
    for folder in &folders {
        folder.open("a.rs");
    }
    let told = failures();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].starts_with("Volt rust: It did not start: "),
        "{told:?}"
    );
    let state = world.state("rust");
    assert!(matches!(state, Some(PluginState::Failed(_))), "{state:?}");
    // The user has tried it again.
    world.plugins.restart(&id("rust")).unwrap();
    assert_eq!(failures().len(), 1);
}

/// How many compiled programs there are.
fn files(folder: &Path) -> usize {
    let entries = folder.read_dir().map(|it| it.map(Result::unwrap));
    let entries = entries.into_iter().flatten();
    let count = entries.map(|it| match it.path() {
        path if path.is_dir() => files(&path),
        // What it says of the use of a program is written later.
        path => usize::from(path.extension().is_none()),
    });
    count.sum()
}

/// The compiled program is kept beside the plugins, and another one has its own.
#[test]
fn a_program_is_compiled_once() {
    if !is_alone("a_program_is_compiled_once") {
        return;
    }
    let mut world = World::new();
    world.list.add_volt("rust", &["rust"], "", &volt(""));
    let folder = world.folder("one");
    let compiled = Directory::plugins_directory().unwrap().join(".compiled");
    folder.open("a.rs");
    assert_eq!((folder.starts(), files(&compiled)), (1, 1));
    world.plugins.restart(&id("rust")).unwrap();
    assert_eq!((folder.starts(), files(&compiled)), (1, 1));

    world.list = Repository::new(&source(world.root.path()));
    let other = volt("(drop (i32.const 1))");
    world.list.add_volt("rust", &["rust"], "", &other);
    world.plugins.install(&id("rust")).unwrap();
    assert_eq!((folder.starts(), files(&compiled)), (1, 2));
}
