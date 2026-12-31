//! The plugins of a folder from their installation to their end, over the servers that they start.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::{
    cell::RefCell,
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, Sender};
use futures::channel::mpsc::UnboundedReceiver;
use jsonrpc_lite::JsonRpc;
use parking_lot::Mutex;
use process::Environment;
use serde_json::{Value, json};

use lsp_types::request::{Request, Shutdown};
use paths::Directory;

use lsp::{
    Host as _, LocalHost, PluginId, Plugins, RpcError, Running, Said, Sayer,
    ServedFolders, ServersNotification, ServersOfFolder, ServersRpc, ToldDocument,
    VoltID,
    psp::{PluginHandlerNotification, PluginServerRpc, PluginServerRpcHandler},
};

use plugin::{
    Error, LocalPlugins, News, PluginState, Store,
    catalog::PluginCatalog,
    install::{FetchedVolt, not_put_back, remove_left_installs},
    messages::{FolderMessage, FolderPlugins},
    test_support::{
        READ, Repository, archive, end_servers_after, hold_back, is_alone, volt,
        volt_able_to, volt_that,
    },
    volt::{VoltActivation, VoltMetadata},
    wasi::{load_volt, reason},
};

/// The servers of a workspace that has a.rs, with a volt installed that tells of its first message.
struct World {
    folder: tempfile::TempDir,
    file: PathBuf,
    volt: VoltMetadata,
    servers: ServersRpc,
    sayer: Sayer,
    plugins: LocalPlugins,
    catalog: Shared,
    news: RefCell<UnboundedReceiver<News>>,
    /// How the changes that go on beside the test have ended.
    ended: (Sender<String>, Receiver<String>),
}

#[derive(Clone, Copy, PartialEq)]
enum Place {
    Installed,
    /// Under development, in its own folder that Lapce is given the path of.
    ExtraPath,
    /// The same, with a link to it in the plugins folder.
    Linked,
}

impl World {
    fn start(activation: &str, is_off: bool) -> Self {
        Self::start_volt(Place::Installed, activation, is_off, |_| volt(""))
    }

    /// Starts it with a volt at `place`, of the text that `wat` gives for its folder. The file is
    /// open, unless the volt is for its language: the test opens it then.
    fn start_volt(
        place: Place,
        activation: &str,
        is_off: bool,
        wat: impl FnOnce(&Path) -> String,
    ) -> Self {
        let world = Self::without_document(place, activation, is_off, wat);
        if activation != WITH_RUST {
            world.open(&world.file);
        }
        world
    }

    fn without_document(
        place: Place,
        activation: &str,
        is_off: bool,
        wat: impl FnOnce(&Path) -> String,
    ) -> Self {
        let folder = tempfile::tempdir().unwrap();
        Directory::set_home(&folder.path().join("home")).unwrap();
        let file = folder.path().join("workspace/a.rs");
        fs::create_dir(file.parent().unwrap()).unwrap();
        fs::write(&file, "").unwrap();
        let plugins = Directory::plugins_directory().unwrap();
        let own = folder.path().join("own");
        let plugin = match place {
            Place::Installed => plugins.join("test.volt"),
            Place::ExtraPath | Place::Linked => own.clone(),
        };
        fs::create_dir(&plugin).unwrap();
        if place == Place::Linked {
            link(&own, &plugins.join("linked"));
        }
        let about = format!(
            "name = \"volt\"\nversion = \"0.1.0\"\nauthor = \"test\"\n\
                 display-name = \"Volt\"\ndescription = \"\"\n\
                 wasm = \"volt.wat\"\n[activation]\n{activation}\n"
        );
        fs::write(plugin.join("volt.toml"), about).unwrap();
        fs::write(plugin.join("volt.wat"), wat(&plugin)).unwrap();
        let volt = load_volt(&plugin).unwrap();

        let workspace = file.parent().map(std::path::Path::to_path_buf);
        let extra = match place {
            Place::ExtraPath => vec![own],
            Place::Installed | Place::Linked => Vec::new(),
        };
        let plugins = LocalPlugins::new(extra);
        if is_off {
            plugins.turn_off(&volt.id()).unwrap();
        }
        let source = folder.path().join("source");
        // Until a test makes one there is nothing to install from.
        plugins.install_from(move || {
            source.join("index.toml").exists().then(|| source.clone())
        });
        let news = plugins.news();
        let sayer = Sayer::new();
        let servers = ServersRpc::new(sayer.clone(), Environment::inherited());
        let catalog =
            PluginCatalog::new(workspace, plugins.clone(), servers.clone());
        let catalog = Shared(Arc::new(Mutex::new(catalog)));
        let mut all =
            ServersOfFolder::new(servers.clone(), Box::new(catalog.clone()));
        thread::spawn(move || all.mainloop());
        Self {
            folder,
            file,
            volt,
            servers,
            sayer,
            plugins,
            catalog,
            news: RefCell::new(news),
            ended: crossbeam_channel::unbounded(),
        }
    }

    /// Opens the file as a document.
    fn open(&self, path: &Path) {
        self.servers.did_open_document(1, path, &"".into(), 0);
    }

    fn state(&self) -> PluginState {
        self.plugins.list().plugins[0].state.clone()
    }

    /// Whether the volt is to end as nobody needs it.
    fn is_idle(&self) -> bool {
        self.catalog.next_end().is_some()
    }

    /// The next thing the person is told of the volt, if it comes within `seconds`.
    fn told_within(&self, seconds: u64) -> Option<String> {
        self.titled_within(seconds).map(|(_, text)| text)
    }

    /// The same, with the title of a message.
    fn titled_within(&self, seconds: u64) -> Option<(String, String)> {
        let end = Instant::now() + Duration::from_secs(seconds);
        loop {
            while let Ok(news) = self.news.borrow_mut().try_recv() {
                if let News::Failed(error) = news {
                    return Some((String::new(), error.to_string()));
                }
            }
            if let Ok(ended) = self.ended.1.try_recv() {
                return Some((String::new(), ended));
            }
            // They come by ways of their own, so it looks at each in turns.
            let soon = Instant::now() + Duration::from_millis(5);
            match self.sayer.rx().recv_deadline(soon.min(end)) {
                Ok(Said::MessageSent { title, message }) => {
                    return Some((title, message.message));
                }
                Err(_) if Instant::now() >= end => return None,
                _ => {}
            }
        }
    }

    fn told(&self) -> String {
        self.told_within(60).expect("the volt is told of")
    }

    /// Until the volt has started and been given both of its first messages.
    fn wait_started(&self) {
        assert_eq!(self.told(), "message 1");
        assert_eq!(self.told(), "message 2");
    }

    fn wait_until(what: &str, is_so: impl Fn() -> bool) {
        for _ in 0..200 {
            if is_so() {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
        panic!("{what}: not in 20 seconds");
    }

    /// The names of the servers "one" and "two" whose process runs.
    fn running(&self) -> Vec<&'static str> {
        let runs = |name: &&str| runs(&self.pid(name));
        ["one", "two"].into_iter().filter(runs).collect()
    }

    fn hover(&self) -> Result<lsp_types::Hover, RpcError> {
        let (sender, answers) = std::sync::mpsc::channel();
        let at = lsp_types::Position::new(0, 0);
        self.servers.hover(&self.file, at, move |_, answer| {
            sender.send(answer).unwrap();
        });
        let answer = answers.recv_timeout(Duration::from_secs(20));
        answer.expect("the hover is answered")
    }

    fn pid(&self, name: &str) -> String {
        let folder = self.volt.dir.as_ref().unwrap();
        fs::read_to_string(folder.join(name)).unwrap()
    }

    /// Changes the plugin beside the test, which is told of an error.
    fn change(
        &self,
        change: fn(&LocalPlugins, &VoltID) -> Result<(), Error>,
        done: Option<&'static str>,
    ) {
        let (plugins, id) = (self.plugins.clone(), self.volt.id());
        let ended = self.ended.0.clone();
        thread::spawn(move || {
            let told = match change(&plugins, &id) {
                Ok(()) => done.map(str::to_string),
                Err(error) => Some(error.to_string()),
            };
            // The test can have ended.
            told.is_none_or(|told| ended.send(told).is_ok())
        });
    }

    fn install(&self) {
        self.change(Store::install, None);
    }

    fn remove(&self) {
        self.change(Store::remove, Some("removed"));
    }

    fn turn_off(&self) {
        self.plugins.turn_off(&self.volt.id()).unwrap();
    }

    fn turn_on(&self) {
        self.plugins.turn_on(&self.volt.id()).unwrap();
    }

    fn restart(&self) {
        self.plugins.restart(&self.volt.id()).unwrap();
    }

    fn turn_off_and_on(&self) {
        self.turn_off();
        self.turn_on();
        self.wait_started();
    }

    fn uninstall(&self) {
        self.remove();
        assert_eq!(self.told(), "removed");
        assert!(!self.volt.dir.as_ref().unwrap().exists());
        assert_eq!(self.told_within(2), None);
    }

    /// Has the archive in the list as version 0.2.0 of the plugin, and gives where it is.
    fn list_archive(&self, archive: &[u8]) -> PathBuf {
        let mut list = Repository::new(&self.folder.path().join("source"));
        list.add("volt", "0.2.0", &["rust"], "", archive)
    }

    fn list_next(&self) {
        self.list_archive(&next_version(&self.volt));
    }
}

fn runs(pid: &str) -> bool {
    let mut kill = Environment::inherited().command("kill");
    let output = kill.args(["-0", pid.trim()]).output().unwrap();
    output.status.success()
}

const AT_ONCE: &str = "workspace-contains = [\"**/*.rs\"]";
const WITH_RUST: &str = "language = [\"rust\"]";

#[test]
fn a_plugin_turned_off_starts_when_it_is_turned_on() {
    if !is_alone("a_plugin_turned_off_starts_when_it_is_turned_on") {
        return;
    }
    let world = World::start(AT_ONCE, false);
    world.wait_started();
    for _ in 0..2 {
        world.turn_off_and_on();
    }
    assert_eq!(world.told_within(2), None, "it started once each time");
}

/// What the workspace has is no reason to start anything, somebody has to work with it.
#[test]
fn a_volt_waits_for_a_document() {
    if !is_alone("a_volt_waits_for_a_document") {
        return;
    }
    let start = |activation| {
        World::without_document(Place::Installed, activation, false, |_| volt(""))
    };
    let world = start(AT_ONCE);
    assert_eq!(world.told_within(2), None);
    // Its own text does not matter, that there is work in the workspace does.
    world.open(&world.file.with_file_name("notes.txt"));
    world.wait_started();
}

/// The volt of Rust names both, and its server must not start for a text beside the code.
#[test]
fn a_volt_of_a_language_waits_for_a_document_of_it() {
    if !is_alone("a_volt_of_a_language_waits_for_a_document_of_it") {
        return;
    }
    let both = format!("{WITH_RUST}\n{AT_ONCE}");
    let world =
        World::without_document(Place::Installed, &both, false, |_| volt(""));
    world.open(&world.file.with_file_name("README.md"));
    assert_eq!(world.told_within(2), None);
    world.open(&world.file);
    world.wait_started();
}

/// The file is open before the volt has said that it wants to hear of files.
#[test]
fn a_volt_is_told_of_the_file_that_has_started_it() {
    if !is_alone("a_volt_is_told_of_the_file_that_has_started_it") {
        return;
    }
    let world = World::start_volt(Place::Installed, WITH_RUST, false, |_| {
        volt_able_to(
            &json!({ "textDocumentSync": 1 }),
            "wasi_snapshot_preview1",
            // After `initialize` and `initialized`.
            3,
            &[(5000, "told")],
            &format!(
                "(call $write_file (i32.const 5000) (i32.const 4)
                   (i32.const {READ}) (global.get $len))
                 (call $tell (i32.const 5000) (i32.const 4))"
            ),
        )
    });
    let text = "fn main() {}".into();
    world.servers.did_open_document(1, &world.file, &text, 0);
    assert_eq!(world.told_within(20).as_deref(), Some("told"));
    let told = world.volt.dir.as_ref().unwrap().join("told");
    let told: Value = serde_json::from_slice(&fs::read(told).unwrap()).unwrap();
    assert_eq!(told["method"], "textDocument/didOpen");
    assert_eq!(told["params"]["textDocument"]["text"], "fn main() {}");
}

/// Starts the servers of a workspace that has the file `path`, with `.gitignore`, and a volt that is for
/// workspaces with a `Cargo.toml`.
fn with_manifest_at(path: &str) -> World {
    let activation = "workspace-contains = [\"*/Cargo.toml\"]";
    World::start_volt(Place::Installed, activation, false, |plugin| {
        let of_test = plugin.ancestors().find(|at| at.join("workspace").is_dir());
        let workspace = of_test.unwrap().join("workspace");
        fs::write(workspace.join(".gitignore"), "node_modules\n").unwrap();
        let file = workspace.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "").unwrap();
        volt("")
    })
}

#[test]
fn a_file_of_the_workspace_starts_the_plugin_for_it() {
    if is_alone("a_file_of_the_workspace_starts_the_plugin_for_it") {
        with_manifest_at("tools/a/Cargo.toml").wait_started();
    }
}

/// A package among the dependencies can have one for another language.
#[test]
fn an_ignored_file_starts_no_plugin() {
    if is_alone("an_ignored_file_starts_no_plugin") {
        let world = with_manifest_at("node_modules/a/rust/Cargo.toml");
        assert_eq!(world.told_within(4), None);
    }
}

#[test]
fn a_volt_that_names_no_language_is_needed_by_any_open_file() {
    if is_alone("a_volt_that_names_no_language_is_needed_by_any_open_file") {
        is_needed(&format!("language = []\n{AT_ONCE}"), true);
    }
}

#[test]
fn a_volt_of_a_language_is_needed_only_by_a_file_of_it() {
    if is_alone("a_volt_of_a_language_is_needed_only_by_a_file_of_it") {
        is_needed(WITH_RUST, false);
    }
}

/// The volt is needed as long as a file that it is for is open. Another one can come soon, so it does not
/// end with the last one at once.
fn is_needed(activation: &str, is_for_all: bool) {
    let world =
        World::without_document(Place::Installed, activation, false, |_| volt(""));
    let notes = world.file.with_file_name("notes.txt");
    world.open(&world.file);
    world.wait_started();
    assert!(!world.is_idle(), "{activation}");
    world.open(&notes);
    world.servers.did_close_document(1, &world.file);
    if is_for_all {
        world.servers.did_close_document(1, &notes);
    }
    World::wait_until("nobody needs it", || world.is_idle());
    let left = world.catalog.next_end().unwrap() - Instant::now();
    assert!(left > Duration::from_mins(1), "{activation}: {left:?}");
    world.open(if is_for_all { &notes } else { &world.file });
    World::wait_until("it is needed again", || !world.is_idle());
    assert_eq!(world.state(), PluginState::Running);
}

/// The archive with version 0.2.0 of `volt`, in place of its 0.1.0.
fn next_version(volt: &VoltMetadata) -> Vec<u8> {
    let folder = tempfile::tempdir().unwrap();
    for name in ["volt.toml", "volt.wat"] {
        let text = fs::read_to_string(volt.dir.as_ref().unwrap().join(name));
        let text = text.unwrap().replace("0.1.0", "0.2.0");
        fs::write(folder.path().join(name), text).unwrap();
    }
    archive(folder.path())
}

/// The plugins and what is on its way to be one, not what is written down beside them.
fn plugins_there() -> Vec<PathBuf> {
    let mut all = list(&Directory::plugins_directory().unwrap());
    all.retain(|path| {
        !path.ends_with(".choice.json") && !path.ends_with(".compiled")
    });
    all
}

fn list(folder: &Path) -> Vec<PathBuf> {
    let entries = folder.read_dir().unwrap().flatten();
    let mut paths: Vec<_> = entries.map(|entry| entry.path()).collect();
    paths.sort();
    paths
}

/// The names and texts in `folder`, and what the folder of plugins has.
fn files(folder: &Path) -> (Vec<(PathBuf, Vec<u8>)>, Vec<PathBuf>) {
    let files = list(folder).into_iter();
    (
        files
            .map(|path| (path.clone(), fs::read(path).unwrap()))
            .collect(),
        plugins_there(),
    )
}

/// An update leaves the plugin as it was, running, and is told, once `list` has made the archive.
fn a_failed_update_changes_nothing(list: impl FnOnce(&World), why: &str) {
    let world = World::start(AT_ONCE, false);
    world.wait_started();
    let folder = world.volt.dir.clone().unwrap();
    let before = files(&folder);
    list(&world);
    world.install();
    let told = world.told();
    assert!(told.contains(why), "{told}");
    // Of one that fails after it has ended the old one, that one starts again.
    assert_eq!(world.told_within(1), None, "nothing is started or ended");
    assert_eq!(files(&folder), before);
    // One that does not run would start.
    world.turn_on();
    assert_eq!(world.told_within(2), None, "it has run on");
}

#[test]
fn an_update_whose_archive_is_missing_changes_nothing() {
    if is_alone("an_update_whose_archive_is_missing_changes_nothing") {
        a_failed_update_changes_nothing(
            |world| fs::remove_file(world.list_archive(b"")).unwrap(),
            "test.volt was not installed: ",
        );
    }
}

#[test]
fn an_update_with_another_checksum_changes_nothing() {
    if is_alone("an_update_with_another_checksum_changes_nothing") {
        a_failed_update_changes_nothing(
            |world| {
                let next = next_version(&world.volt);
                let archive = world.list_archive(b"another one");
                fs::write(archive, next).unwrap();
            },
            "it was not unpacked",
        );
    }
}

#[test]
fn an_update_that_is_not_whole_changes_nothing() {
    if is_alone("an_update_that_is_not_whole_changes_nothing") {
        a_failed_update_changes_nothing(
            |world| {
                let next = next_version(&world.volt);
                world.list_archive(&next[..next.len() / 2]);
            },
            "test.volt was not installed: ",
        );
    }
}

#[test]
fn an_update_without_a_volt_toml_changes_nothing() {
    if is_alone("an_update_without_a_volt_toml_changes_nothing") {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("other"), "").unwrap();
        a_failed_update_changes_nothing(
            |world| drop(world.list_archive(&archive(folder.path()))),
            "volt.toml",
        );
    }
}

/// The list and the archive are not of one build.
#[test]
fn an_update_to_another_version_than_listed_changes_nothing() {
    if is_alone("an_update_to_another_version_than_listed_changes_nothing") {
        a_failed_update_changes_nothing(
            |world| {
                let same = archive(world.volt.dir.as_ref().unwrap());
                world.list_archive(&same);
            },
            "it is test.volt 0.1.0 inside",
        );
    }
}

/// The plugin as it is installed.
fn installed(world: &World) -> Option<VoltMetadata> {
    load_volt(world.volt.dir.as_ref().unwrap()).ok()
}

/// Updates a plugin that runs, and does `meanwhile` with it when half of the update is here.
fn update_and(meanwhile: impl FnOnce(&World)) -> World {
    let world = World::start(AT_ONCE, false);
    world.wait_started();
    let (half, is_half) = std::sync::mpsc::channel();
    let (go_on, goes_on) = std::sync::mpsc::channel();
    let archive = world.list_archive(&next_version(&world.volt));
    hold_back(&archive, move || {
        half.send(()).unwrap();
        goes_on.recv().unwrap();
    });
    world.install();
    is_half.recv_timeout(Duration::from_secs(60)).unwrap();
    assert_eq!(world.told_within(1), None, "the old one runs");
    let found = plugin::wasi::find_all_volts(&[]);
    assert_eq!(found.len(), 1, "what is here of the new one is no plugin");
    assert_eq!(installed(&world).unwrap().version, "0.1.0");
    meanwhile(&world);
    go_on.send(()).unwrap();
    world
}

fn only_plugin_is(world: &World, version: Option<&str>) {
    for _ in 0..100 {
        let of_plugin = installed(world).map(|volt| volt.version);
        let count = plugins_there().len();
        if of_plugin.as_deref() == version && count == version.iter().count() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("{:?} {:?}", installed(world), plugins_there());
}

#[test]
fn an_update_takes_the_place_of_the_old_version() {
    if is_alone("an_update_takes_the_place_of_the_old_version") {
        let world = update_and(|_| {});
        world.wait_started();
        assert_eq!(world.told_within(1), None, "once");
        only_plugin_is(&world, Some("0.2.0"));
    }
}

#[test]
fn an_update_ends_the_servers_of_the_old_version() {
    if !is_alone("an_update_ends_the_servers_of_the_old_version") {
        return;
    }
    let world = with_two_servers(true, "");
    let pids = ["one", "two"].map(|name| world.pid(name));
    world.list_archive(b"no archive");
    world.install();
    assert!(world.told().contains("was not installed: "));
    thread::sleep(Duration::from_secs(1));
    assert_eq!(world.running(), ["one", "two"], "of one that failed");

    world.list_next();
    world.install();
    World::wait_until("both are ended", || !pids.iter().any(|pid| runs(pid)));
    only_plugin_is(&world, Some("0.2.0"));
}

#[test]
fn a_plugin_turned_off_during_its_update_stays_off() {
    if is_alone("a_plugin_turned_off_during_its_update_stays_off") {
        let world = update_and(World::turn_off);
        assert_eq!(world.told_within(2), None);
        only_plugin_is(&world, Some("0.2.0"));
        world.turn_on();
        world.wait_started();
    }
}

#[test]
fn a_plugin_uninstalled_during_its_update_stays_away() {
    if is_alone("a_plugin_uninstalled_during_its_update_stays_away") {
        let world = update_and(World::uninstall);
        assert_eq!(world.told_within(2), None);
        only_plugin_is(&world, None);
    }
}

fn keep_from_removal(folder: &Path) {
    fs::remove_dir_all(folder).unwrap();
    fs::write(folder, "").unwrap();
}

#[test]
fn an_update_goes_on_after_a_failed_uninstall() {
    if !is_alone("an_update_goes_on_after_a_failed_uninstall") {
        return;
    }
    let world = update_and(|world| {
        keep_from_removal(world.volt.dir.as_ref().unwrap());
        world.remove();
        let told = world.told();
        assert!(told.starts_with("Volt was not removed: "), "{told}");
    });
    world.wait_started();
    only_plugin_is(&world, Some("0.2.0"));
}

#[test]
fn an_update_that_cannot_take_the_place_leaves_the_old_version_running() {
    if !is_alone(
        "an_update_that_cannot_take_the_place_leaves_the_old_version_running",
    ) {
        return;
    }
    let world = update_and(|_| {
        // Where the old version would be moved to.
        let plugins = plugins_there();
        let is_new = |path: &&PathBuf| !path.ends_with("test.volt");
        let new = plugins.iter().find(is_new).unwrap();
        fs::create_dir_all(new.join("old/in the way")).unwrap();
    });
    let told = world.told();
    assert!(told.contains("was not installed: "), "{told}");
    world.wait_started();
    only_plugin_is(&world, Some("0.1.0"));
}

fn make_old(folder: &Path, days: u64) {
    let age = Duration::from_secs(days * 25 * 60 * 60);
    let then = std::time::SystemTime::now() - age;
    fs::File::open(folder).unwrap().set_modified(then).unwrap();
}

#[test]
fn what_an_install_left_that_was_cut_short_goes_a_day_later() {
    let plugins = tempfile::tempdir().unwrap();
    let of = |name: &str, days: u64| {
        let folder = plugins.path().join(name);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("file"), "").unwrap();
        make_old(&folder, days);
        folder
    };
    let (left, young) = (of(".install-a", 1), of(".install-b", 0));
    let plugin = of("test.volt", 1);
    remove_left_installs(plugins.path());
    assert!(!left.exists() && young.exists() && plugin.exists());
}

#[test]
fn an_update_of_a_plugin_that_is_off_leaves_it_off() {
    if !is_alone("an_update_of_a_plugin_that_is_off_leaves_it_off") {
        return;
    }
    let world = World::start(AT_ONCE, true);
    world.list_next();
    world.install();
    assert_eq!(world.told_within(3), None);
    only_plugin_is(&world, Some("0.2.0"));
    world.turn_on();
    world.wait_started();
    // After an uninstall it is a new one.
    world.turn_off();
    world.uninstall();
    world.install();
    world.wait_started();
}

/// Does with a plugin that does `end` after its first message all that can be done with one,
/// where each start of it tells `starts`.
fn all_can_be_done(end: &str, starts: [&str; 2]) {
    let world = World::start_volt(Place::Installed, AT_ONCE, false, |_| volt(end));
    let started = |what: &str| {
        assert_eq!([world.told(), world.told()], starts, "{what}");
        assert_eq!(world.told_within(1), None, "{what}: once");
    };
    started("the start");
    world.turn_off();
    assert_eq!(world.told_within(1), None, "off");
    world.turn_on();
    started("on");
    world.restart();
    started("reloaded");
    world.list_next();
    world.install();
    started("updated");
    world.uninstall();
}

#[test]
fn all_can_be_done_with_a_plugin_that_runs() {
    if is_alone("all_can_be_done_with_a_plugin_that_runs") {
        all_can_be_done("", ["message 1", "message 2"]);
    }
}

#[test]
fn all_can_be_done_with_a_plugin_that_has_stopped() {
    if is_alone("all_can_be_done_with_a_plugin_that_has_stopped") {
        let stopped = "Volt has stopped: it exited with code 3. \
                           Restart on the page Plugins of the settings starts it again.";
        let end = "(call $proc_exit (i32.const 3))";
        all_can_be_done(end, ["message 1", stopped]);
    }
}

/// One that has said that it can do something is a server itself, and nothing goes on without it.
#[test]
fn a_plugin_that_is_a_server_has_failed_when_it_stops() {
    if !is_alone("a_plugin_that_is_a_server_has_failed_when_it_stops") {
        return;
    }
    end_servers_after(Duration::from_millis(50));
    let dies = |then| {
        let can = json!({ "hoverProvider": true });
        volt_able_to(&can, "wasi_snapshot_preview1", 2, &[], then)
    };
    let world = World::start_volt(Place::Installed, WITH_RUST, false, |_| {
        dies("unreachable")
    });
    let state = || world.plugins.list().plugins[0].state.clone();
    let has_failed = || {
        matches!(state(), PluginState::Failed(why)
            if why.starts_with("It has stopped: wasm trap"))
    };
    // How many times the user is told of it, until nothing comes for two seconds.
    let told = || {
        let rest = Duration::from_secs(2);
        let said = std::iter::from_fn(|| world.sayer.rx().recv_timeout(rest).ok());
        said.filter(
            |it| matches!(it, Said::ServerFailed { name, .. } if name == "Volt"),
        )
        .count()
    };
    world.open(&world.file);
    World::wait_until("it has failed", has_failed);
    assert_eq!(told(), 1);
    // Another file changes nothing while it is not started again.
    world.open(&world.file.with_file_name("b.rs"));
    assert_eq!((told(), has_failed()), (0, true));

    // One that runs the next time has not failed any more.
    let program = world.volt.dir.as_ref().unwrap().join("volt.wat");
    fs::write(program, dies("")).unwrap();
    world.servers.did_close_document(1, &world.file);
    world
        .servers
        .did_close_document(1, &world.file.with_file_name("b.rs"));
    thread::sleep(Duration::from_secs(1));
    world.open(&world.file);
    World::wait_until("it runs", || state() == PluginState::Running);
    assert_eq!(told(), 0);
}

#[test]
fn a_plugin_that_does_not_start_is_told() {
    if !is_alone("a_plugin_that_does_not_start_is_told") {
        return;
    }
    let world = World::start_volt(Place::Installed, AT_ONCE, false, |_| {
        "(module (import \"lapce\" \"no_such\" (func)))".to_string()
    });
    let starts = || {
        let told = world.told();
        assert!(told.starts_with("Volt did not start: "), "{told}");
        assert!(told.contains("lapce::no_such"), "{told}");
        assert!(
            told.ends_with(
                ". Restart on the page Plugins of the settings tries it again."
            ),
            "{told}"
        );
        assert_eq!(world.told_within(1), None, "once");
    };
    starts();
    world.restart();
    starts();
    world.uninstall();
}

#[test]
fn a_plugin_turned_off_before_its_language_comes_does_not_start() {
    if !is_alone("a_plugin_turned_off_before_its_language_comes_does_not_start") {
        return;
    }
    let world = World::start(WITH_RUST, false);
    World::wait_until("it is found", || {
        world.plugins.list().plugins[0].state == PluginState::Sleeping
    });
    assert_eq!(world.told_within(1), None);
    world.turn_off();
    world.open(&world.file);
    assert_eq!(world.told_within(2), None, "it is off");
    world.turn_on();
    world.wait_started();
}

#[test]
fn a_plugin_can_be_uninstalled_while_it_runs() {
    if !is_alone("a_plugin_can_be_uninstalled_while_it_runs") {
        return;
    }
    let world = World::start(AT_ONCE, false);
    world.wait_started();
    world.uninstall();
}

#[test]
fn a_plugin_that_cannot_be_uninstalled_is_told() {
    if !is_alone("a_plugin_that_cannot_be_uninstalled_is_told") {
        return;
    }
    let world = World::start(WITH_RUST, true);
    // Nothing can be written into a file as into a folder, nor be removed from it.
    let dir = world.volt.dir.clone().unwrap();
    fs::remove_dir_all(&dir).unwrap();
    fs::write(&dir, "").unwrap();
    world.remove();
    let told = world.told();
    assert!(told.starts_with("Volt was not removed: "), "{told}");
    assert_eq!(world.told_within(2), None);
}

#[test]
fn a_plugin_that_was_turned_off_can_be_uninstalled() {
    if !is_alone("a_plugin_that_was_turned_off_can_be_uninstalled") {
        return;
    }
    let world = World::start(AT_ONCE, false);
    world.wait_started();
    world.turn_off();
    world.uninstall();
}

#[test]
fn a_plugin_that_has_not_started_can_be_uninstalled() {
    if !is_alone("a_plugin_that_has_not_started_can_be_uninstalled") {
        return;
    }
    let world = World::start(WITH_RUST, true);
    world.uninstall();
}

/// Has a file by its name for its process, and one more once it is initialized. It answers
/// `initialize`, and any other request as if it were for a hover.
const SERVER: &str = r#"#!/bin/sh
file="$(dirname "$0")/$1"
echo $$ > "$file"
while read -r header; do
  length=$(printf %s "$header" | tr -dc 0-9)
  read -r blank
  message=$(dd bs=1 count="$length" 2> /dev/null)
  method=$(printf %s "$message" | sed -n 's/.*"method":"\([^"]*\)".*/\1/p')
  if [ "$method" = "$(cat "$(dirname "$0")/dies-at" 2> /dev/null)" ]; then
    exit 1
  fi
  if [ "$method" = "$(cat "$(dirname "$0")/hangs-at" 2> /dev/null)" ]; then
    exec sleep 600
  fi
  id=$(printf %s "$message" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  if [ -z "$id" ]; then
    touch "$file.initialized"
    continue
  fi
  refusal="$(dirname "$0")/refusal"
  if [ -e "$refusal" ]; then
    answer="{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":$(cat "$refusal")}"
    printf 'Content-Length: %s\r\n\r\n%s' "${#answer}" "$answer"
    exit 1
  fi
  result='{"capabilities":{"hoverProvider":true},"contents":"from the server"}'
  answer="{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":$result}"
  printf 'Content-Length: %s\r\n\r\n%s' "${#answer}" "$answer"
  if [ "$method" = "$(cat "$(dirname "$0")/dies-after" 2> /dev/null)" ]; then
    exit 1
  fi
done
"#;

/// Starts a volt that starts the servers "one" and "two", by a request or in the older way,
/// by a notification, does what `then` says, and waits for them.
fn with_two_servers(by_request: bool, then: &str) -> World {
    let world = starting_two_servers(by_request, then, |_| {});
    assert_eq!(world.told(), "started");
    World::wait_until("both are initialized", || {
        ["one", "two"].iter().all(|name| {
            let file = format!("{name}.initialized");
            world.volt.dir.as_ref().unwrap().join(file).exists()
        })
    });
    world
}

/// The same, where `prepare` is given the folder with the program "server" before the start.
/// The volt writes what it is answered to "answer-one" and "answer-two".
fn starting_two_servers(
    by_request: bool,
    then: &str,
    prepare: impl FnOnce(&Path),
) -> World {
    World::start_volt(Place::Installed, AT_ONCE, false, |folder| {
        let volt = volt_of_two_servers(folder, by_request, then);
        prepare(folder);
        volt
    })
}

/// The volt itself, with the program of its servers in `folder`.
fn volt_of_two_servers(folder: &Path, by_request: bool, then: &str) -> String {
    let path = folder.join("server");
    fs::write(&path, SERVER).unwrap();
    let start = |name: &str| {
        let mut start = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "host/startLspServer",
            "params": {
                "serverUri": lsp_types::Url::from_file_path(&path).unwrap(),
                "serverArgs": [name],
                "documentSelector": [{ "language": "rust" }],
                "options": null,
            },
        });
        if by_request {
            start["id"] = 7.into();
        }
        start.to_string()
    };
    let (one, two) = (start("one"), start("two"));
    let then = format!(
        "(call $write (i32.const 1) (i32.const 5000) (i32.const {}))
            (call $host_handle_rpc)
            (call $write_file (i32.const 6600) (i32.const 10) (i32.const 2097152)
              (call $read_all (i32.const 0) (i32.const 2097152)))
            (call $write (i32.const 1) (i32.const 7000) (i32.const {}))
            (call $host_handle_rpc)
            (call $write_file (i32.const 6700) (i32.const 10) (i32.const 2097152)
              (call $read_all (i32.const 0) (i32.const 2097152)))
            (call $tell (i32.const 6500) (i32.const 7))
            {then}",
        one.len(),
        two.len()
    );
    let texts = [
        (5000, one.as_str()),
        (7000, two.as_str()),
        (6500, "started"),
        (6600, "answer-one"),
        (6700, "answer-two"),
    ];
    volt_that("wasi_snapshot_preview1", 1, &texts, &then)
}

/// How many threads this process has, once those that only start something are gone.
fn threads() -> usize {
    let count = || {
        // Linux has a folder for each, and its `ps` has no such list.
        if let Ok(all) = Path::new("/proc/self/task").read_dir() {
            return all.count();
        }
        let id = std::process::id().to_string();
        let mut ps = Environment::inherited().command("ps");
        let output = ps.args(["-M", "-p", &id]).output().unwrap();
        assert!(output.status.success());
        // The first line names the columns.
        String::from_utf8(output.stdout).unwrap().lines().count() - 1
    };
    let mut last = count();
    let mut same = 0;
    for _ in 0..200 {
        thread::sleep(Duration::from_millis(20));
        let now = count();
        same = if now == last { same + 1 } else { 0 };
        if same == 15 {
            return now;
        }
        last = now;
    }
    panic!("the number of threads does not settle");
}

#[test]
fn a_plugin_without_an_open_file_has_no_thread_and_no_process() {
    if !is_alone("a_plugin_without_an_open_file_has_no_thread_and_no_process") {
        return;
    }
    end_servers_after(Duration::from_millis(50));
    let before = threads();
    let world =
        World::without_document(Place::Installed, WITH_RUST, false, |folder| {
            volt_of_two_servers(folder, true, "")
        });
    let waiting = threads();
    // Not exactly one more: a thread of the system that was there before can be gone by now.
    assert!(
        waiting <= before + 1,
        "{before} and then {waiting}: more than the one of the servers"
    );
    let has_run = || world.volt.dir.as_ref().unwrap().join("one").exists();
    assert!(!has_run());

    world.open(&world.file);
    assert_eq!(world.told(), "started");
    assert!(threads() > waiting);
    assert_eq!(world.running(), ["one", "two"]);

    world.servers.did_close_document(1, &world.file);
    World::wait_until("both are ended", || world.running().is_empty());
}

/// As the window has them, in a folder that it opens and leaves.
#[test]
fn a_restart_ends_the_servers_and_a_closed_folder_runs_nothing() {
    if !is_alone("a_restart_ends_the_servers_and_a_closed_folder_runs_nothing") {
        return;
    }
    let world =
        World::without_document(Place::Installed, WITH_RUST, false, |folder| {
            volt_of_two_servers(folder, true, "")
        });
    let cwd = world.file.parent().unwrap();
    let folders = ServedFolders::new(
        lsp::IDLE,
        Environment::inherited(),
        Arc::new(world.plugins.clone()),
    );
    let host = LocalHost::new(folders.clone());
    let _document = ToldDocument::open(
        folders.clone(),
        cwd.to_path_buf(),
        world.file.clone(),
        1,
        "".into(),
        0,
    );
    let one = world.volt.dir.as_ref().unwrap().join("one");
    let pid = || {
        let written = fs::read_to_string(&one).unwrap_or_default();
        written.ends_with('\n').then_some(written)
    };
    World::wait_until("it runs", || pid().is_some());
    let first = pid().unwrap();
    assert!(runs(&first));

    host.restart(cwd);
    World::wait_until("another one runs", || pid().is_some_and(|it| it != first));
    World::wait_until("the first is ended", || !runs(&first));
    assert_eq!(world.state(), PluginState::Running);

    folders.close(cwd);
    World::wait_until("nothing runs", || world.state() == PluginState::Sleeping);
}

fn both_run_until_the_plugin_is_turned_off(by_request: bool) {
    let world = with_two_servers(by_request, "");
    thread::sleep(Duration::from_secs(1));
    assert_eq!(world.running(), ["one", "two"]);
    world.turn_off();
    World::wait_until("both are ended", || world.running().is_empty());
}

#[test]
fn both_servers_of_a_plugin_run_until_it_is_turned_off() {
    if is_alone("both_servers_of_a_plugin_run_until_it_is_turned_off") {
        both_run_until_the_plugin_is_turned_off(true);
    }
}

#[test]
fn so_do_servers_that_were_started_by_a_notification() {
    if is_alone("so_do_servers_that_were_started_by_a_notification") {
        both_run_until_the_plugin_is_turned_off(false);
    }
}

#[test]
fn a_language_server_outlives_its_plugin_until_that_is_turned_off() {
    if !is_alone("a_language_server_outlives_its_plugin_until_that_is_turned_off") {
        return;
    }
    let world = with_two_servers(true, "unreachable");
    let hover = || world.hover();
    for _ in 0..2 {
        let Ok(hover) = hover() else {
            panic!("a server answers");
        };
        let text = serde_json::to_string(&hover.contents).unwrap();
        assert_eq!(text, "\"from the server\"");
    }
    assert_eq!(world.running(), ["one", "two"]);
    let state = world.plugins.list().plugins[0].state.clone();
    assert_eq!(state, PluginState::Running, "its servers do the work");
    world.turn_off();
    assert!(hover().is_err(), "nothing is there to answer");
    World::wait_until("both are ended", || world.running().is_empty());
}

#[test]
fn a_request_is_answered_when_the_servers_die_of_it() {
    if !is_alone("a_request_is_answered_when_the_servers_die_of_it") {
        return;
    }
    let world = with_two_servers(true, "");
    let folder = world.volt.dir.as_ref().unwrap();
    fs::write(folder.join("dies-at"), "textDocument/hover").unwrap();
    assert!(world.hover().is_err());
    World::wait_until("both are ended", || world.running().is_empty());
    assert!(world.hover().is_err(), "of servers that are gone");
}

#[test]
fn a_server_that_dies_before_it_has_started_is_done_with() {
    if !is_alone("a_server_that_dies_before_it_has_started_is_done_with") {
        return;
    }
    let world = starting_two_servers(false, "", |folder| {
        fs::write(folder.join("dies-at"), "initialize").unwrap();
    });
    // One that nobody has waited for counts as running still.
    World::wait_until("both are done with", || {
        let folder = world.volt.dir.as_ref().unwrap();
        let has_started = |name| folder.join(name).exists();
        ["one", "two"].into_iter().all(has_started) && world.running().is_empty()
    });
    assert!(world.hover().is_err());
}

/// The person is told once of each server that did not start, and a volt that has asked for
/// them by a request is answered with the same reason and goes on.
fn servers_that_do_not_start_are_told(
    by_request: bool,
    why: &str,
    prepare: impl FnOnce(&Path),
) {
    // As the volt asks for it: the folder that the servers have can be spelled in another way.
    let mut program = PathBuf::new();
    let world = starting_two_servers(by_request, "", |folder| {
        program = folder.join("server");
        prepare(folder);
    });
    let folder = world.volt.dir.as_ref().unwrap();
    let not_started = format!("{} could not be started: {why}", program.display());
    let mut told: Vec<_> = (0..3).filter_map(|_| world.titled_within(60)).collect();
    if !by_request {
        told.sort_by_key(|(_, text)| text == "started");
    }
    let expected = [&not_started, &not_started, "started"];
    assert_eq!(
        told,
        expected.map(|text| ("Plugin: Volt".to_string(), text.to_string()))
    );
    assert_eq!(world.told_within(1), None, "once");
    for name in ["answer-one", "answer-two"] {
        let answer = fs::read_to_string(folder.join(name)).unwrap();
        if !by_request {
            assert_eq!(answer, "");
            continue;
        }
        let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(answer["id"], 7);
        assert_eq!(answer["error"]["message"], *not_started);
    }
}

const NO_PROGRAM: &str = "No such file or directory (os error 2)";

fn without_a_program(folder: &Path) {
    fs::remove_file(folder.join("server")).unwrap();
}

#[test]
fn a_server_whose_program_is_missing_is_told() {
    if is_alone("a_server_whose_program_is_missing_is_told") {
        servers_that_do_not_start_are_told(true, NO_PROGRAM, without_a_program);
    }
}

/// As after the user has installed what was missing, without a word to Aigent.
#[test]
fn a_server_that_runs_the_next_time_has_not_failed_any_more() {
    if !is_alone("a_server_that_runs_the_next_time_has_not_failed_any_more") {
        return;
    }
    end_servers_after(Duration::from_millis(50));
    let world = starting_two_servers(true, "", without_a_program);
    let state = || world.plugins.list().plugins[0].state.clone();
    World::wait_until("it has failed", || {
        matches!(state(), PluginState::Failed(_))
    });
    world.servers.did_close_document(1, &world.file);
    thread::sleep(Duration::from_secs(1));
    assert!(matches!(state(), PluginState::Failed(_)), "{:?}", state());
    fs::write(world.volt.dir.as_ref().unwrap().join("server"), SERVER).unwrap();
    world.open(&world.file);
    World::wait_until("it runs", || state() == PluginState::Running);
}

#[test]
fn so_is_one_that_was_to_start_by_a_notification() {
    if is_alone("so_is_one_that_was_to_start_by_a_notification") {
        servers_that_do_not_start_are_told(false, NO_PROGRAM, without_a_program);
    }
}

#[test]
fn so_is_one_that_stops_before_it_is_ready() {
    if is_alone("so_is_one_that_stops_before_it_is_ready") {
        let why = "it stopped before it was ready";
        servers_that_do_not_start_are_told(true, why, |folder| {
            fs::write(folder.join("dies-at"), "initialize").unwrap();
        });
    }
}

/// It stops right after its answer, and that is no reason in place of its own.
#[test]
fn a_server_that_refuses_to_start_is_told_in_its_own_words() {
    if is_alone("a_server_that_refuses_to_start_is_told_in_its_own_words") {
        let words = "no licence\n".repeat(40);
        let refusal = serde_json::json!({ "code": -32600, "message": words });
        let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
        let why = format!("{}...", &line[..200]);
        servers_that_do_not_start_are_told(true, &why, |folder| {
            fs::write(folder.join("refusal"), refusal.to_string()).unwrap();
        });
    }
}

#[test]
fn a_plugin_goes_on_when_its_server_stops_as_soon_as_it_is_ready() {
    if !is_alone("a_plugin_goes_on_when_its_server_stops_as_soon_as_it_is_ready") {
        return;
    }
    let world = starting_two_servers(true, "", |folder| {
        fs::write(folder.join("dies-after"), "initialize").unwrap();
    });
    let folder = world.volt.dir.as_ref().unwrap();
    World::wait_until("the volt has gone on with two answers", || {
        ["answer-one", "answer-two"].iter().all(|name| {
            fs::read_to_string(folder.join(name)).is_ok_and(|text| !text.is_empty())
        })
    });
}

/// A volt that waits for a server that does not answer `initialize` goes on when `end` ends it,
/// and the server ends too. Nobody is told of either.
fn a_volt_that_waits_ends(end: impl FnOnce(&World)) -> World {
    let world = starting_two_servers(true, "", |folder| {
        fs::write(folder.join("hangs-at"), "initialize").unwrap();
    });
    let folder = world.volt.dir.as_ref().unwrap();
    let has_pid = || {
        fs::read_to_string(folder.join("one")).is_ok_and(|pid| pid.ends_with('\n'))
    };
    World::wait_until("the first is on its way", has_pid);
    let pid = world.pid("one");
    assert_eq!(world.told_within(1), None);
    assert!(runs(&pid) && !folder.join("answer-one").exists());
    end(&world);
    World::wait_until("the server is ended", || !runs(&pid));
    world
}

#[test]
fn a_plugin_that_waits_for_its_server_can_be_turned_off() {
    if !is_alone("a_plugin_that_waits_for_its_server_can_be_turned_off") {
        return;
    }
    let world = a_volt_that_waits_ends(World::turn_off);
    let answer = world.volt.dir.as_ref().unwrap().join("answer-one");
    World::wait_until("the volt has gone on", || answer.exists());
    assert_eq!(world.told_within(1), None);
}

#[test]
fn a_plugin_that_waits_for_its_server_can_be_reloaded() {
    if !is_alone("a_plugin_that_waits_for_its_server_can_be_reloaded") {
        return;
    }
    let world = a_volt_that_waits_ends(|world| {
        let folder = world.volt.dir.as_ref().unwrap();
        fs::remove_file(folder.join("hangs-at")).unwrap();
        world.restart();
    });
    assert_eq!(world.told(), "started");
    assert_eq!(world.told_within(1), None);
    assert_eq!(world.running(), ["one", "two"]);
}

#[test]
fn a_plugin_that_waits_for_its_server_can_be_updated() {
    if !is_alone("a_plugin_that_waits_for_its_server_can_be_updated") {
        return;
    }
    let world = a_volt_that_waits_ends(|world| {
        world.list_next();
        world.install();
    });
    // The new version comes without the program.
    for _ in 0..2 {
        assert!(world.told().ends_with(NO_PROGRAM));
    }
    assert_eq!(world.told(), "started");
    assert_eq!(world.told_within(1), None);
    only_plugin_is(&world, Some("0.2.0"));
}

#[test]
fn the_errors_of_a_plugin_go_when_it_stops() {
    if !is_alone("the_errors_of_a_plugin_go_when_it_stops") {
        return;
    }
    let errors = serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": {
            "uri": "file:///C:/a.rs",
            "diagnostics": [{
                "range": {
                    "start": { "line": 0, "character": 0 },
                    "end": { "line": 0, "character": 1 },
                },
                "message": "an error",
            }],
        },
    })
    .to_string();
    let world = World::start_volt(Place::Installed, AT_ONCE, false, |_| {
        let then = format!(
            "(call $write (i32.const 1) (i32.const 5000) (i32.const {}))
                (call $host_handle_rpc)
                unreachable",
            errors.len()
        );
        let texts = [(5000, errors.as_str())];
        let wasi = "wasi_snapshot_preview1";
        volt_that(wasi, 1, &texts, &then)
    });
    let mut left = 0;
    let mut has_stopped = false;
    while let Ok(said) = world
        .sayer
        .rx()
        .recv_timeout(Duration::from_secs(if has_stopped { 2 } else { 60 }))
    {
        match said {
            Said::DiagnosticsPublished { diagnostics, .. } => {
                left = diagnostics.diagnostics.len();
            }
            Said::MessageSent { .. } => has_stopped = true,
            _ => {}
        }
    }
    assert!(has_stopped);
    assert_eq!(left, 0, "errors of a plugin that has stopped");
}

#[test]
fn a_plugin_that_lapce_did_not_install_keeps_its_folder() {
    if !is_alone("a_plugin_that_lapce_did_not_install_keeps_its_folder") {
        return;
    }
    let world = World::start_volt(Place::ExtraPath, AT_ONCE, false, |_| volt(""));
    world.wait_started();
    world.turn_off_and_on();
    world.remove();
    let told = world.told();
    assert!(told.contains("did not install"), "{told}");
    assert!(world.volt.dir.as_ref().unwrap().join("volt.toml").exists());
    // One that does not run would start.
    world.turn_on();
    assert_eq!(world.told_within(2), None, "it has run on");
}

#[test]
fn of_a_linked_plugin_only_the_link_is_uninstalled() {
    if !is_alone("of_a_linked_plugin_only_the_link_is_uninstalled") {
        return;
    }
    let world = World::start_volt(Place::Linked, AT_ONCE, false, |_| volt(""));
    world.wait_started();
    world.turn_off_and_on();
    let own = world.volt.dir.clone().unwrap();
    let linked = Directory::plugins_directory().unwrap().join("linked");
    world.remove();
    assert_eq!(world.told(), "removed");
    assert!(linked.symlink_metadata().is_err(), "the link is gone");
    assert!(own.join("volt.toml").exists());

    // An update takes the place of the link, not of what it leads to.
    let place = Directory::plugins_directory().unwrap().join("test.volt");
    link(&own, &place);
    world.list_next();
    world.plugins.install(&world.volt.id()).unwrap();
    assert!(place.symlink_metadata().unwrap().is_dir());
    assert_eq!(load_volt(&place).unwrap().version, "0.2.0");
    assert_eq!(load_volt(&own).unwrap().version, "0.1.0");
}

fn link(folder: &Path, link: &Path) {
    fs::symlink(folder, link).unwrap();
}

/// A catalog that the test can look into while the servers of the folder have it.
#[derive(Clone)]
struct Shared(Arc<Mutex<PluginCatalog>>);

impl Plugins for Shared {
    fn file_opened(&mut self, language: &str, running: &mut Running) {
        self.0.lock().file_opened(language, running);
    }

    fn look_for_idle(&mut self, running: &Running) {
        self.0.lock().look_for_idle(running);
    }

    fn next_end(&self) -> Option<Instant> {
        self.0.lock().next_end()
    }

    fn end_idle(&mut self, running: &mut Running) {
        self.0.lock().end_idle(running);
    }

    fn restart(&mut self, running: &mut Running) {
        self.0.lock().restart(running);
    }

    fn is_wanted(&self, id: &VoltID) -> bool {
        self.0.lock().is_wanted(id)
    }

    fn name_of(&self, id: &VoltID) -> Option<String> {
        self.0.lock().name_of(id)
    }

    fn hear(&mut self, running: &mut Running) {
        self.0.lock().hear(running);
    }

    fn server_started(&mut self, id: &VoltID) {
        self.0.lock().server_started(id);
    }

    fn failed(&mut self, id: &VoltID, why: &str) -> bool {
        self.0.lock().failed(id, why)
    }
}

/// A folder whose plugins and servers a test gives their notifications itself.
struct Folder {
    rpc: ServersRpc,
    plugins: Shared,
    servers: ServersOfFolder,
}

impl Folder {
    fn new() -> Self {
        let rpc = ServersRpc::new(Sayer::new(), Environment::inherited());
        let catalog = PluginCatalog::new(None, LocalPlugins::default(), rpc.clone());
        let plugins = Shared(Arc::new(Mutex::new(catalog)));
        let servers = ServersOfFolder::new(rpc.clone(), Box::new(plugins.clone()));
        Self {
            rpc,
            plugins,
            servers,
        }
    }

    fn offer(&mut self, volt: &VoltMetadata) {
        let offer = FolderMessage::Offer(vec![volt.clone()]);
        self.tell_plugins(offer);
    }

    fn stop(&mut self, volt: &VoltMetadata) {
        self.tell_plugins(FolderMessage::Stop(volt.id()));
    }

    /// As if a file had started it, without its program.
    fn start(&self, volt: &VoltMetadata) {
        let mut plugins = self.plugins.0.lock();
        plugins.unactivated_volts.remove(&volt.id());
        plugins.active.insert(volt.id(), volt.clone());
    }

    fn tell_plugins(&mut self, message: FolderMessage) {
        let (own, messages) = FolderPlugins::new(self.rpc.clone());
        own.tell(message);
        self.plugins.0.lock().messages = messages;
        self.tell(ServersNotification::PluginsWoken);
    }

    fn tell(&mut self, notification: ServersNotification) {
        self.servers.handle_notification(notification);
    }

    /// How many plugins wait for what activates them.
    fn unactivated(&self) -> usize {
        self.plugins.0.lock().unactivated_volts.len()
    }
}

/// The plugin of `version`, in the folder of plugins.
fn installed_volt(version: &str) -> VoltMetadata {
    let plugins = Directory::plugins_directory().unwrap();
    let folder = plugins.join("test.volt");
    fs::create_dir(&folder).unwrap();
    let about = format!(
        "name = \"volt\"\nversion = \"{version}\"\nauthor = \"test\"\n\
             display-name = \"Volt\"\ndescription = \"\"\n"
    );
    fs::write(folder.join("volt.toml"), about).unwrap();
    load_volt(&folder).unwrap()
}

#[test]
fn a_swap_that_fails_half_way_is_undone() {
    if !is_alone("a_swap_that_fails_half_way_is_undone") {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    Directory::set_home(&folder.path().join("home")).unwrap();
    let volt = installed_volt("0.1.0");
    let plugins = Directory::plugins_directory().unwrap();
    // There is nothing in it to take the place.
    let fetched = FetchedVolt {
        id: volt.id(),
        folder: tempfile::tempdir_in(plugins).unwrap(),
    };
    assert!(fetched.put_in_place().is_err());
    assert_eq!(load_volt(volt.dir.as_ref().unwrap()).unwrap(), volt);
}

/// Swaps 0.1.0 for a version that cannot take its place yet, and does `meanwhile` with the
/// place and the folder of the new one once the old one has left. Gives the place too.
fn swap_and(
    folder: &Path,
    meanwhile: impl FnOnce(&Path, &Path),
) -> (PathBuf, anyhow::Result<VoltMetadata>) {
    Directory::set_home(&folder.join("home")).unwrap();
    let volt = installed_volt("0.1.0");
    let place = volt.dir.clone().unwrap();
    let plugins = Directory::plugins_directory().unwrap();
    let mut builder = tempfile::Builder::new();
    let fetched = FetchedVolt {
        id: volt.id(),
        folder: builder.prefix(".install-").tempdir_in(plugins).unwrap(),
    };
    let new = fetched.new_folder();
    let swap = thread::spawn(move || fetched.put_in_place());
    for _ in 0..100 {
        if !place.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    meanwhile(&place, &new);
    (place, swap.join().unwrap())
}

#[test]
fn a_new_version_that_is_held_for_a_moment_is_tried_again() {
    if !is_alone("a_new_version_that_is_held_for_a_moment_is_tried_again") {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let (place, swapped) = swap_and(folder.path(), |_, new| {
        let about = "name = \"volt\"\nversion = \"0.2.0\"\nauthor = \"test\"\n\
                         display-name = \"Volt\"\ndescription = \"\"\n";
        let written = new.with_file_name("written");
        fs::create_dir(&written).unwrap();
        fs::write(written.join("volt.toml"), about).unwrap();
        fs::rename(written, new).unwrap();
    });
    assert_eq!(swapped.unwrap().version, "0.2.0");
    let left = plugins_there();
    assert_eq!(left.len(), 1, "{left:?} and not only {place:?}");
}

#[test]
fn an_old_version_that_cannot_be_put_back_is_kept() {
    if !is_alone("an_old_version_that_cannot_be_put_back_is_kept") {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let (_, swapped) = swap_and(folder.path(), |place, new| {
        fs::create_dir(place).unwrap();
        fs::write(place.join("other"), "").unwrap();
        fs::create_dir(new).unwrap();
    });
    let told = reason(&swapped.unwrap_err());
    let kept = told.split("the old version is in ").nth(1);
    let kept = kept.and_then(|told| told.split(", and").next());
    let kept = Path::new(kept.expect(&told));
    assert_eq!(load_volt(kept).unwrap().version, "0.1.0");

    // Of a long reason, what is told is cut.
    let long = std::io::Error::other("long ".repeat(50));
    let told = reason(&not_put_back(kept, &long));
    assert!(told.contains(&format!("{},", kept.display())), "{told}");

    // Nor does a later install remove it, as it does with others of that age.
    let plugins = Directory::plugins_directory().unwrap();
    let other = plugins.join(".install-other");
    fs::create_dir_all(other.join("new")).unwrap();
    for folder in [&other, kept.parent().unwrap()] {
        make_old(folder, 1);
    }
    remove_left_installs(&plugins);
    assert!(!other.exists());
    assert!(kept.join("volt.toml").exists());
}

/// The catalog hears of a plugin when it has started, which can be after it was turned off.
#[test]
fn what_starts_after_it_was_turned_off_is_ended() {
    if !is_alone("what_starts_after_it_was_turned_off_is_ended") {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    Directory::set_home(&home.path().join("home")).unwrap();
    let mut folder = Folder::new();
    let volt = VoltMetadata {
        name: "volt".to_string(),
        version: "0.1.0".to_string(),
        display_name: "Volt".to_string(),
        author: "test".to_string(),
        description: String::new(),
        icon: None,
        repository: None,
        wasm: None,
        color_themes: None,
        icon_themes: None,
        dir: None,
        activation: Some(VoltActivation {
            language: Some(vec!["rust".to_string()]),
            workspace_contains: None,
        }),
        config: None,
    };
    let started = |spawned_by: Option<PluginId>| {
        let (sender, messages) = crossbeam_channel::unbounded();
        let id = volt.id();
        (
            PluginServerRpcHandler::new(id, spawned_by, None, sender),
            messages,
        )
    };
    let is_told_to_end = |messages: &crossbeam_channel::Receiver<JsonRpc>| {
        messages
            .try_iter()
            .any(|m| m.get_method() == Some(Shutdown::METHOD))
    };
    let loaded = ServersNotification::PluginServerLoaded;

    // Turned off while it waits for its language.
    folder.offer(&volt);
    assert_eq!(folder.unactivated(), 1);
    folder.stop(&volt);
    assert_eq!(folder.unactivated(), 0);

    // Turned off while it starts.
    let (late, messages) = started(None);
    folder.tell(loaded(late));
    assert!(folder.servers.running().is_empty() && is_told_to_end(&messages));

    // Turned on again, with a server on its way when it is turned off and on.
    folder.start(&volt);
    let (first, first_messages) = started(None);
    let (server, server_messages) = started(Some(first.plugin_id));
    folder.tell(loaded(first));
    assert_eq!(folder.servers.running().len(), 1);
    folder.stop(&volt);
    assert!(folder.servers.running().is_empty() && is_told_to_end(&first_messages));
    folder.start(&volt);
    folder.tell(loaded(server));
    assert!(folder.servers.running().is_empty() && is_told_to_end(&server_messages));

    // A server that dies before the word that it runs is here.
    let (dead, dead_messages) = started(None);
    let died = ServersNotification::ServerStopped(dead.plugin_id);
    folder.tell(died);
    folder.tell(loaded(dead));
    assert!(folder.servers.running().is_empty() && is_told_to_end(&dead_messages));

    // Both starts of a plugin turned off and on while it started.
    let (earlier, earlier_messages) = started(None);
    let (later, later_messages) = started(None);
    let (its_server, _server_messages) = started(Some(later.plugin_id));
    let ids = [later.plugin_id, its_server.plugin_id];
    folder.tell(loaded(earlier));
    // Its server can be heard of before the plugin itself.
    folder.tell(loaded(its_server));
    folder.tell(loaded(later));
    assert!(is_told_to_end(&earlier_messages) && !is_told_to_end(&later_messages));
    assert_eq!(
        folder
            .servers
            .running()
            .keys()
            .copied()
            .collect::<HashSet<_>>(),
        ids.into()
    );

    // The same of a server that the plugin waits for.
    let (dead, _dead_messages) = started(Some(ids[0]));
    let dead_id = dead.plugin_id;
    let died = ServersNotification::ServerStopped(dead_id);
    folder.tell(died);
    folder.tell(loaded(dead));
    let is_told = |rpc| {
        let PluginServerRpc::Handler(rpc) = rpc else {
            return false;
        };
        matches!(rpc, PluginHandlerNotification::SpawnedPluginFailed { plugin_id, .. }
                if plugin_id == dead_id)
    };
    assert!(
        folder.servers.running()[&ids[0]]
            .queued()
            .into_iter()
            .any(is_told)
    );
}
