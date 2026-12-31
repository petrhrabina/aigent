//! The plugins of a folder from their installation to their end, over the servers that they start.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use futures::channel::mpsc::UnboundedReceiver;
use jsonrpc_lite::JsonRpc;
use parking_lot::Mutex;
use process::Environment;
use serde_json::{Value, json};

use lsp_types::request::{Request, Shutdown};
use paths::Directory;
use rpc::{
    core::{CoreNotification, CoreRpc, CoreRpcHandler},
    plugin::{PluginId, VoltID},
    proxy::{ProxyNotification, ProxyRequest, ProxyResponse, ProxyRpcHandler},
};

use lsp::{
    LocalServes, PluginSource, Plugins, Running, ServersNotification,
    ServersOfFolder, ServersRpc,
    psp::{PluginHandlerNotification, PluginServerRpc, PluginServerRpcHandler},
};
use root::Serves;

use plugin::{
    LocalPlugins, News, PluginsRpc,
    catalog::{PluginCatalog, PluginCatalogNotification},
    install::{
        FetchedVolt, install_theme, not_put_back, remove_left_installs,
        uninstall_theme,
    },
    test_support::{
        READ, end_servers_after, is_alone, volt, volt_able_to, volt_that,
    },
    volt::{VoltActivation, VoltMetadata},
    wasi::{load_volt, reason},
};

/// Gives a folder its plugins, and the test the way to them.
struct Handed(LocalPlugins, crossbeam_channel::Sender<PluginsRpc>);

impl PluginSource for Handed {
    fn of_folder(
        &self,
        workspace: Option<PathBuf>,
        servers: ServersRpc,
    ) -> Box<dyn Plugins> {
        let catalog = self.0.catalog(workspace, servers);
        self.1.send(catalog.plugin_rpc.clone()).unwrap();
        Box::new(catalog)
    }
}

/// A proxy whose workspace has a.rs, with a volt installed that tells of its first message.
struct Proxy {
    _folder: tempfile::TempDir,
    file: PathBuf,
    volt: VoltMetadata,
    rpc: ProxyRpcHandler,
    core: CoreRpcHandler,
    volts: PluginsRpc,
    news: RefCell<UnboundedReceiver<News>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Place {
    Installed,
    /// Under development, in its own folder that Lapce is given the path of.
    ExtraPath,
    /// The same, with a link to it in the plugins folder.
    Linked,
}

impl Proxy {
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
        let proxy = Self::without_document(place, activation, is_off, wat);
        if activation != WITH_RUST {
            proxy.open(proxy.file.clone());
        }
        proxy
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

        let (core, proxy) = (CoreRpcHandler::new(), ProxyRpcHandler::new());
        let workspace = file.parent().map(std::path::Path::to_path_buf);
        let off = if is_off { vec![volt.id()] } else { Vec::new() };
        let extra = if place == Place::ExtraPath {
            vec![own]
        } else {
            Vec::new()
        };
        let plugins = LocalPlugins {
            disabled: off,
            extra_paths: extra,
            ..LocalPlugins::default()
        };
        let news = plugins.news.subscribe();
        let (sender, handed) = crossbeam_channel::bounded(1);
        let serves = LocalServes::new(
            Environment::inherited(),
            Arc::new(Handed(plugins, sender)),
        );
        let (rpc, core_rpc) = (proxy.clone(), core.clone());
        thread::spawn(move || {
            rpc.mainloop(&mut serves.handler(core_rpc, rpc.clone()));
        });
        proxy.initialize(workspace, 0, 0);
        let volts = handed.recv().unwrap();
        Self {
            _folder: folder,
            file,
            volt,
            rpc: proxy,
            core,
            volts,
            news: RefCell::new(news),
        }
    }

    /// Opens the file as a document.
    fn open(&self, path: PathBuf) {
        self.rpc.notification(ProxyNotification::DocumentOpened {
            id: 1,
            path,
            text: "".into(),
            rev: 0,
        });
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
                let told = match news {
                    News::Installed(..) => continue,
                    News::Removed(_) => "removed".to_string(),
                    News::NotInstalled(_, why) => format!("not installed: {why}"),
                };
                return Some((String::new(), told));
            }
            // The two come by ways of their own, so it looks at both in turns.
            let soon = Instant::now() + Duration::from_millis(5);
            match self.core.rx().recv_deadline(soon.min(end)) {
                Ok(CoreRpc::Notification(rpc)) => {
                    if let CoreNotification::ShowMessage { title, message } = *rpc {
                        return Some((title, message.message));
                    }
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

    fn hover(&self) -> Result<ProxyResponse, rpc::RpcError> {
        let (sender, answers) = std::sync::mpsc::channel();
        let hover = ProxyRequest::GetHover {
            request_id: 1,
            path: self.file.clone(),
            position: lsp_types::Position::new(0, 0),
        };
        self.rpc.request_async(hover, move |answer| {
            sender.send(answer).unwrap();
        });
        let answer = answers.recv_timeout(Duration::from_secs(20));
        answer.expect("the hover is answered")
    }

    fn pid(&self, name: &str) -> String {
        let folder = self.volt.dir.as_ref().unwrap();
        fs::read_to_string(folder.join(name)).unwrap()
    }

    fn turn_off_and_on(&self) {
        self.volts.disable_volt(self.volt.info());
        self.volts.enable_volt(self.volt.info());
        self.wait_started();
    }

    fn uninstall(&self) {
        self.volts.remove_volt(self.volt.clone());
        assert_eq!(self.told(), "removed");
        assert!(!self.volt.dir.as_ref().unwrap().exists());
        assert_eq!(self.told_within(2), None);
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
    let proxy = Proxy::start(AT_ONCE, false);
    proxy.wait_started();
    for _ in 0..2 {
        proxy.turn_off_and_on();
    }
    assert_eq!(proxy.told_within(2), None, "it started once each time");
}

/// What the workspace has is no reason to start anything, somebody has to work with it.
#[test]
fn a_volt_waits_for_a_document() {
    if !is_alone("a_volt_waits_for_a_document") {
        return;
    }
    let start = |activation| {
        Proxy::without_document(Place::Installed, activation, false, |_| volt(""))
    };
    let proxy = start(AT_ONCE);
    assert_eq!(proxy.told_within(2), None);
    // Its own text does not matter, that there is work in the workspace does.
    proxy.open(proxy.file.with_file_name("notes.txt"));
    proxy.wait_started();
}

/// The volt of Rust names both, and its server must not start for a text beside the code.
#[test]
fn a_volt_of_a_language_waits_for_a_document_of_it() {
    if !is_alone("a_volt_of_a_language_waits_for_a_document_of_it") {
        return;
    }
    let both = format!("{WITH_RUST}\n{AT_ONCE}");
    let proxy =
        Proxy::without_document(Place::Installed, &both, false, |_| volt(""));
    proxy.open(proxy.file.with_file_name("README.md"));
    assert_eq!(proxy.told_within(2), None);
    proxy.open(proxy.file.clone());
    proxy.wait_started();
}

/// The file is open before the volt has said that it wants to hear of files.
#[test]
fn a_volt_is_told_of_the_file_that_has_started_it() {
    if !is_alone("a_volt_is_told_of_the_file_that_has_started_it") {
        return;
    }
    let proxy = Proxy::start_volt(Place::Installed, WITH_RUST, false, |_| {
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
    proxy.rpc.notification(ProxyNotification::DocumentOpened {
        id: 1,
        path: proxy.file.clone(),
        text: "fn main() {}".into(),
        rev: 0,
    });
    assert_eq!(proxy.told_within(20).as_deref(), Some("told"));
    let told = proxy.volt.dir.as_ref().unwrap().join("told");
    let told: Value = serde_json::from_slice(&fs::read(told).unwrap()).unwrap();
    assert_eq!(told["method"], "textDocument/didOpen");
    assert_eq!(told["params"]["textDocument"]["text"], "fn main() {}");
}

/// Starts a proxy whose workspace has the file `path`, with `.gitignore`, and a volt that is for
/// workspaces with a `Cargo.toml`.
fn with_manifest_at(path: &str) -> Proxy {
    let activation = "workspace-contains = [\"*/Cargo.toml\"]";
    Proxy::start_volt(Place::Installed, activation, false, |plugin| {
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
        let proxy = with_manifest_at("node_modules/a/rust/Cargo.toml");
        assert_eq!(proxy.told_within(4), None);
    }
}

/// `folder` as the registry has it.
fn archive(folder: &Path) -> Vec<u8> {
    let mut archive = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    archive.append_dir_all(".", folder).unwrap();
    archive.into_inner().unwrap().finish().unwrap()
}

fn ok(len: usize) -> Vec<u8> {
    format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {len}\r\n\r\n")
        .into_bytes()
}

/// Makes a server of the test's own the registry of plugins. For any plugin it sends `answer`,
/// head and all, and the last half of that only when `go_on` says so.
fn serve(answer: Vec<u8>, go_on: impl Fn() + Send + 'static) {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    #[expect(
        unsafe_code,
        clippy::disallowed_methods,
        reason = "std has no safe way to change the environment of its process, which the code under test reads. nextest gives each test a process of its own"
    )]
    // SAFETY: the test is alone in its process, and nothing else reads the environment now.
    unsafe {
        std::env::set_var(plugin::install::TEST_REGISTRY, &address);
    };
    let at = format!("{address}/archive").into_bytes();
    thread::spawn(move || {
        for client in server.incoming() {
            let mut client = client.unwrap();
            let (mut request, mut byte) = (Vec::new(), [0]);
            while !request.ends_with(b"\r\n\r\n") {
                client.read_exact(&mut byte).unwrap();
                request.extend(byte);
            }
            if request.starts_with(b"GET /archive ") {
                let (first, last) = answer.split_at(answer.len() / 2);
                client.write_all(first).unwrap();
                go_on();
                client.write_all(last).unwrap();
            } else {
                client
                    .write_all(&[ok(at.len()), at.clone()].concat())
                    .unwrap();
            }
        }
    });
}

/// The answer with version 0.2.0 of `volt`, in place of its 0.1.0.
fn next_version(volt: &VoltMetadata) -> Vec<u8> {
    let folder = tempfile::tempdir().unwrap();
    for name in ["volt.toml", "volt.wat"] {
        let text = fs::read_to_string(volt.dir.as_ref().unwrap().join(name));
        // A theme has no code.
        let Ok(text) = text else { continue };
        let text = text.replace("0.1.0", "0.2.0");
        fs::write(folder.path().join(name), text).unwrap();
    }
    let archive = archive(folder.path());
    [ok(archive.len()), archive].concat()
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
        list(&Directory::plugins_directory().unwrap()),
    )
}

/// An update that gets `answer` leaves the plugin as it was, running, and is told.
fn a_failed_update_changes_nothing(answer: Vec<u8>) {
    let proxy = Proxy::start(AT_ONCE, false);
    proxy.wait_started();
    let folder = proxy.volt.dir.clone().unwrap();
    let before = files(&folder);
    serve(answer, || {});
    proxy.volts.install_volt(proxy.volt.info());
    let told = proxy.told();
    assert!(told.starts_with("not installed: "), "{told}");
    assert_eq!(proxy.told_within(1), None, "nothing is started or ended");
    assert_eq!(files(&folder), before);
    // One that does not run would start.
    proxy.volts.enable_volt(proxy.volt.info());
    assert_eq!(proxy.told_within(2), None, "it has run on");
}

#[test]
fn an_update_that_is_refused_changes_nothing() {
    if is_alone("an_update_that_is_refused_changes_nothing") {
        a_failed_update_changes_nothing(
            b"HTTP/1.1 500 No\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
                .to_vec(),
        );
    }
}

#[test]
fn an_update_that_breaks_off_changes_nothing() {
    if is_alone("an_update_that_breaks_off_changes_nothing") {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("volt.toml"), "name = \"volt\"").unwrap();
        let noise: Vec<_> = (0..100_000u32)
            .flat_map(|n| n.wrapping_mul(2_654_435_761).to_le_bytes())
            .collect();
        fs::write(folder.path().join("volt.wat"), noise).unwrap();
        let archive = archive(folder.path());
        let half = &archive[..archive.len() / 2];
        a_failed_update_changes_nothing([&ok(archive.len()), half].concat());
    }
}

#[test]
fn an_update_without_a_volt_toml_changes_nothing() {
    if is_alone("an_update_without_a_volt_toml_changes_nothing") {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("other"), "").unwrap();
        let archive = archive(folder.path());
        a_failed_update_changes_nothing([ok(archive.len()), archive].concat());
    }
}

/// The plugin as it is installed.
fn installed(proxy: &Proxy) -> Option<VoltMetadata> {
    load_volt(proxy.volt.dir.as_ref().unwrap()).ok()
}

/// Updates a plugin that runs, and does `meanwhile` with it when half of the update is here.
fn update_and(meanwhile: impl FnOnce(&Proxy)) -> Proxy {
    let proxy = Proxy::start(AT_ONCE, false);
    proxy.wait_started();
    let (half, is_half) = std::sync::mpsc::channel();
    let (go_on, goes_on) = std::sync::mpsc::channel();
    serve(next_version(&proxy.volt), move || {
        half.send(()).unwrap();
        goes_on.recv().unwrap();
    });
    proxy.volts.install_volt(proxy.volt.info());
    is_half.recv_timeout(Duration::from_secs(60)).unwrap();
    assert_eq!(proxy.told_within(1), None, "the old one runs");
    let found = plugin::wasi::find_all_volts(&[]);
    assert_eq!(found.len(), 1, "what is here of the new one is no plugin");
    assert_eq!(installed(&proxy).unwrap().version, "0.1.0");
    meanwhile(&proxy);
    go_on.send(()).unwrap();
    proxy
}

fn only_plugin_is(proxy: &Proxy, version: Option<&str>) {
    for _ in 0..100 {
        let of_plugin = installed(proxy).map(|volt| volt.version);
        let folder = Directory::plugins_directory().unwrap();
        let count = folder.read_dir().unwrap().count();
        if of_plugin.as_deref() == version && count == version.iter().count() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!(
        "{:?} {:?}",
        installed(proxy),
        list(&Directory::plugins_directory().unwrap())
    );
}

#[test]
fn an_update_takes_the_place_of_the_old_version() {
    if is_alone("an_update_takes_the_place_of_the_old_version") {
        let proxy = update_and(|_| {});
        proxy.wait_started();
        assert_eq!(proxy.told_within(1), None, "once");
        only_plugin_is(&proxy, Some("0.2.0"));
    }
}

#[test]
fn an_update_ends_the_servers_of_the_old_version() {
    if !is_alone("an_update_ends_the_servers_of_the_old_version") {
        return;
    }
    let proxy = with_two_servers(true, "");
    let pids = ["one", "two"].map(|name| proxy.pid(name));
    serve(
        b"HTTP/1.1 404 No\r\nConnection: close\r\n\r\n".to_vec(),
        || {},
    );
    proxy.volts.install_volt(proxy.volt.info());
    assert!(proxy.told().starts_with("not installed: "));
    thread::sleep(Duration::from_secs(1));
    assert_eq!(proxy.running(), ["one", "two"], "of one that failed");

    serve(next_version(&proxy.volt), || {});
    proxy.volts.install_volt(proxy.volt.info());
    Proxy::wait_until("both are ended", || !pids.iter().any(|pid| runs(pid)));
    only_plugin_is(&proxy, Some("0.2.0"));
}

#[test]
fn a_plugin_turned_off_during_its_update_stays_off() {
    if is_alone("a_plugin_turned_off_during_its_update_stays_off") {
        let proxy = update_and(|proxy| proxy.volts.disable_volt(proxy.volt.info()));
        assert_eq!(proxy.told_within(2), None);
        only_plugin_is(&proxy, Some("0.2.0"));
        proxy.volts.enable_volt(proxy.volt.info());
        proxy.wait_started();
    }
}

#[test]
fn a_plugin_uninstalled_during_its_update_stays_away() {
    if is_alone("a_plugin_uninstalled_during_its_update_stays_away") {
        let proxy = update_and(Proxy::uninstall);
        assert_eq!(proxy.told_within(2), None);
        only_plugin_is(&proxy, None);
    }
}

fn keep_from_removal(folder: &Path) {
    fs::remove_dir_all(folder).unwrap();
    fs::write(folder, "").unwrap();
}

#[test]
fn an_update_that_a_failed_uninstall_has_dropped_is_told() {
    if !is_alone("an_update_that_a_failed_uninstall_has_dropped_is_told") {
        return;
    }
    let proxy = update_and(|proxy| {
        keep_from_removal(proxy.volt.dir.as_ref().unwrap());
        proxy.volts.remove_volt(proxy.volt.clone());
        let told = proxy.told();
        assert!(told.starts_with("Could not uninstall Volt"), "{told}");
        let told = proxy.told_within(5).expect("the update's end");
        assert!(told.starts_with("not installed: "), "{told}");
    });
    assert_eq!(proxy.told_within(2), None);
}

#[test]
fn an_update_that_cannot_take_the_place_leaves_the_old_version_running() {
    if !is_alone(
        "an_update_that_cannot_take_the_place_leaves_the_old_version_running",
    ) {
        return;
    }
    let proxy = update_and(|_| {
        // Where the old version would be moved to.
        let plugins = list(&Directory::plugins_directory().unwrap());
        let is_new = |path: &&PathBuf| !path.ends_with("test.volt");
        let new = plugins.iter().find(is_new).unwrap();
        fs::create_dir_all(new.join("old/in the way")).unwrap();
    });
    let told = proxy.told();
    assert!(told.starts_with("not installed: "), "{told}");
    proxy.wait_started();
    only_plugin_is(&proxy, Some("0.1.0"));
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
    let proxy = Proxy::start(AT_ONCE, true);
    serve(next_version(&proxy.volt), || {});
    proxy.volts.install_volt(proxy.volt.info());
    assert_eq!(proxy.told_within(3), None);
    only_plugin_is(&proxy, Some("0.2.0"));
    proxy.volts.enable_volt(proxy.volt.info());
    proxy.wait_started();
    // After an uninstall it is a new one.
    proxy.volts.disable_volt(proxy.volt.info());
    proxy.uninstall();
    proxy.volts.install_volt(proxy.volt.info());
    proxy.wait_started();
}

/// Does with a plugin that does `end` after its first message all that can be done with one,
/// where each start of it tells `starts`.
fn all_can_be_done(end: &str, starts: [&str; 2]) {
    let proxy = Proxy::start_volt(Place::Installed, AT_ONCE, false, |_| volt(end));
    let started = |what: &str| {
        assert_eq!([proxy.told(), proxy.told()], starts, "{what}");
        assert_eq!(proxy.told_within(1), None, "{what}: once");
    };
    started("the start");
    proxy.volts.disable_volt(proxy.volt.info());
    assert_eq!(proxy.told_within(1), None, "off");
    proxy.volts.enable_volt(proxy.volt.info());
    started("on");
    proxy.volts.reload_volt(proxy.volt.clone());
    started("reloaded");
    serve(next_version(&proxy.volt), || {});
    proxy.volts.install_volt(proxy.volt.info());
    started("updated");
    proxy.uninstall();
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
                           Reload Plugin starts it again.";
        let end = "(call $proc_exit (i32.const 3))";
        all_can_be_done(end, ["message 1", stopped]);
    }
}

#[test]
fn a_plugin_that_does_not_start_is_told() {
    if !is_alone("a_plugin_that_does_not_start_is_told") {
        return;
    }
    let proxy = Proxy::start_volt(Place::Installed, AT_ONCE, false, |_| {
        "(module (import \"lapce\" \"no_such\" (func)))".to_string()
    });
    let starts = || {
        let told = proxy.told();
        assert!(told.starts_with("Volt did not start: "), "{told}");
        assert!(told.contains("lapce::no_such"), "{told}");
        assert!(told.ends_with(". Reload Plugin tries it again."), "{told}");
        assert_eq!(proxy.told_within(1), None, "once");
    };
    starts();
    proxy.volts.reload_volt(proxy.volt.clone());
    starts();
    proxy.uninstall();
}

#[test]
fn a_plugin_turned_off_before_its_language_comes_does_not_start() {
    if !is_alone("a_plugin_turned_off_before_its_language_comes_does_not_start") {
        return;
    }
    let proxy = Proxy::start(WITH_RUST, false);
    Proxy::wait_until("it is found", || {
        matches!(proxy.news.borrow_mut().try_recv(), Ok(News::Installed(..)))
    });
    // It is told as installed right before it is told to the catalog.
    assert_eq!(proxy.told_within(1), None);
    proxy.volts.disable_volt(proxy.volt.info());
    let file = proxy.file.clone();
    proxy.open(file);
    assert_eq!(proxy.told_within(2), None, "it is off");
    proxy.volts.enable_volt(proxy.volt.info());
    proxy.wait_started();
}

#[test]
fn a_plugin_can_be_uninstalled_while_it_runs() {
    if !is_alone("a_plugin_can_be_uninstalled_while_it_runs") {
        return;
    }
    let proxy = Proxy::start(AT_ONCE, false);
    proxy.wait_started();
    proxy.uninstall();
}

#[test]
fn a_plugin_that_cannot_be_uninstalled_is_told() {
    if !is_alone("a_plugin_that_cannot_be_uninstalled_is_told") {
        return;
    }
    let proxy = Proxy::start(WITH_RUST, true);
    // Nothing can be written into a file as into a folder, nor be removed from it.
    let dir = proxy.volt.dir.clone().unwrap();
    fs::remove_dir_all(&dir).unwrap();
    fs::write(&dir, "").unwrap();
    proxy.volts.remove_volt(proxy.volt.clone());
    let told = proxy.told();
    assert!(told.contains("Volt"), "{told}");
    assert_eq!(proxy.told_within(2), None);
}

#[test]
fn a_plugin_that_was_turned_off_can_be_uninstalled() {
    if !is_alone("a_plugin_that_was_turned_off_can_be_uninstalled") {
        return;
    }
    let proxy = Proxy::start(AT_ONCE, false);
    proxy.wait_started();
    proxy.volts.disable_volt(proxy.volt.info());
    proxy.uninstall();
}

#[test]
fn a_plugin_that_has_not_started_can_be_uninstalled() {
    if !is_alone("a_plugin_that_has_not_started_can_be_uninstalled") {
        return;
    }
    let proxy = Proxy::start(WITH_RUST, true);
    proxy.uninstall();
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
fn with_two_servers(by_request: bool, then: &str) -> Proxy {
    let proxy = starting_two_servers(by_request, then, |_| {});
    assert_eq!(proxy.told(), "started");
    Proxy::wait_until("both are initialized", || {
        ["one", "two"].iter().all(|name| {
            let file = format!("{name}.initialized");
            proxy.volt.dir.as_ref().unwrap().join(file).exists()
        })
    });
    proxy
}

/// The same, where `prepare` is given the folder with the program "server" before the start.
/// The volt writes what it is answered to "answer-one" and "answer-two".
fn starting_two_servers(
    by_request: bool,
    then: &str,
    prepare: impl FnOnce(&Path),
) -> Proxy {
    Proxy::start_volt(Place::Installed, AT_ONCE, false, |folder| {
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
    let proxy =
        Proxy::without_document(Place::Installed, WITH_RUST, false, |folder| {
            volt_of_two_servers(folder, true, "")
        });
    let waiting = threads();
    assert_eq!(
        waiting - before,
        2,
        "the proxy and the servers, none of a plugin"
    );
    let has_run = || proxy.volt.dir.as_ref().unwrap().join("one").exists();
    assert!(!has_run());

    proxy.open(proxy.file.clone());
    assert_eq!(proxy.told(), "started");
    assert!(threads() > waiting);
    assert_eq!(proxy.running(), ["one", "two"]);

    let path = proxy.file.clone();
    let closed = ProxyNotification::DocumentClosed { id: 1, path };
    proxy.rpc.notification(closed);
    Proxy::wait_until("both are ended", || proxy.running().is_empty());
}

fn both_run_until_the_plugin_is_turned_off(by_request: bool) {
    let proxy = with_two_servers(by_request, "");
    thread::sleep(Duration::from_secs(1));
    assert_eq!(proxy.running(), ["one", "two"]);
    proxy.volts.disable_volt(proxy.volt.info());
    Proxy::wait_until("both are ended", || proxy.running().is_empty());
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
    let proxy = with_two_servers(true, "unreachable");
    let hover = || proxy.hover();
    for _ in 0..2 {
        let Ok(ProxyResponse::HoverResponse { hover, .. }) = hover() else {
            panic!("a server answers");
        };
        let text = serde_json::to_string(&hover.contents).unwrap();
        assert_eq!(text, "\"from the server\"");
    }
    assert_eq!(proxy.running(), ["one", "two"]);
    proxy.volts.disable_volt(proxy.volt.info());
    assert!(hover().is_err(), "nothing is there to answer");
    Proxy::wait_until("both are ended", || proxy.running().is_empty());
}

#[test]
fn a_request_is_answered_when_the_servers_die_of_it() {
    if !is_alone("a_request_is_answered_when_the_servers_die_of_it") {
        return;
    }
    let proxy = with_two_servers(true, "");
    let folder = proxy.volt.dir.as_ref().unwrap();
    fs::write(folder.join("dies-at"), "textDocument/hover").unwrap();
    assert!(proxy.hover().is_err());
    Proxy::wait_until("both are ended", || proxy.running().is_empty());
    assert!(proxy.hover().is_err(), "of servers that are gone");
}

#[test]
fn a_server_that_dies_before_it_has_started_is_done_with() {
    if !is_alone("a_server_that_dies_before_it_has_started_is_done_with") {
        return;
    }
    let proxy = starting_two_servers(false, "", |folder| {
        fs::write(folder.join("dies-at"), "initialize").unwrap();
    });
    // One that nobody has waited for counts as running still.
    Proxy::wait_until("both are done with", || {
        let folder = proxy.volt.dir.as_ref().unwrap();
        let has_started = |name| folder.join(name).exists();
        ["one", "two"].into_iter().all(has_started) && proxy.running().is_empty()
    });
    assert!(proxy.hover().is_err());
}

/// The person is told once of each server that did not start, and a volt that has asked for
/// them by a request is answered with the same reason and goes on.
fn servers_that_do_not_start_are_told(
    by_request: bool,
    why: &str,
    prepare: impl FnOnce(&Path),
) {
    // As the volt asks for it: the folder that the proxy has can be spelled in another way.
    let mut program = PathBuf::new();
    let proxy = starting_two_servers(by_request, "", |folder| {
        program = folder.join("server");
        prepare(folder);
    });
    let folder = proxy.volt.dir.as_ref().unwrap();
    let not_started = format!("{} could not be started: {why}", program.display());
    let mut told: Vec<_> = (0..3).filter_map(|_| proxy.titled_within(60)).collect();
    if !by_request {
        told.sort_by_key(|(_, text)| text == "started");
    }
    let expected = [&not_started, &not_started, "started"];
    assert_eq!(
        told,
        expected.map(|text| ("Plugin: Volt".to_string(), text.to_string()))
    );
    assert_eq!(proxy.told_within(1), None, "once");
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
    let proxy = starting_two_servers(true, "", |folder| {
        fs::write(folder.join("dies-after"), "initialize").unwrap();
    });
    let folder = proxy.volt.dir.as_ref().unwrap();
    Proxy::wait_until("the volt has gone on with two answers", || {
        ["answer-one", "answer-two"].iter().all(|name| {
            fs::read_to_string(folder.join(name)).is_ok_and(|text| !text.is_empty())
        })
    });
}

/// A volt that waits for a server that does not answer `initialize` goes on when `end` ends it,
/// and the server ends too. Nobody is told of either.
fn a_volt_that_waits_ends(end: impl FnOnce(&Proxy)) -> Proxy {
    let proxy = starting_two_servers(true, "", |folder| {
        fs::write(folder.join("hangs-at"), "initialize").unwrap();
    });
    let folder = proxy.volt.dir.as_ref().unwrap();
    let has_pid = || {
        fs::read_to_string(folder.join("one")).is_ok_and(|pid| pid.ends_with('\n'))
    };
    Proxy::wait_until("the first is on its way", has_pid);
    let pid = proxy.pid("one");
    assert_eq!(proxy.told_within(1), None);
    assert!(runs(&pid) && !folder.join("answer-one").exists());
    end(&proxy);
    Proxy::wait_until("the server is ended", || !runs(&pid));
    proxy
}

#[test]
fn a_plugin_that_waits_for_its_server_can_be_turned_off() {
    if !is_alone("a_plugin_that_waits_for_its_server_can_be_turned_off") {
        return;
    }
    let proxy =
        a_volt_that_waits_ends(|proxy| proxy.volts.disable_volt(proxy.volt.info()));
    let answer = proxy.volt.dir.as_ref().unwrap().join("answer-one");
    Proxy::wait_until("the volt has gone on", || answer.exists());
    assert_eq!(proxy.told_within(1), None);
}

#[test]
fn a_plugin_that_waits_for_its_server_can_be_reloaded() {
    if !is_alone("a_plugin_that_waits_for_its_server_can_be_reloaded") {
        return;
    }
    let proxy = a_volt_that_waits_ends(|proxy| {
        let folder = proxy.volt.dir.as_ref().unwrap();
        fs::remove_file(folder.join("hangs-at")).unwrap();
        proxy.volts.reload_volt(proxy.volt.clone());
    });
    assert_eq!(proxy.told(), "started");
    assert_eq!(proxy.told_within(1), None);
    assert_eq!(proxy.running(), ["one", "two"]);
}

#[test]
fn a_plugin_that_waits_for_its_server_can_be_updated() {
    if !is_alone("a_plugin_that_waits_for_its_server_can_be_updated") {
        return;
    }
    let proxy = a_volt_that_waits_ends(|proxy| {
        serve(next_version(&proxy.volt), || {});
        proxy.volts.install_volt(proxy.volt.info());
    });
    // The new version comes without the program.
    for _ in 0..2 {
        assert!(proxy.told().ends_with(NO_PROGRAM));
    }
    assert_eq!(proxy.told(), "started");
    assert_eq!(proxy.told_within(1), None);
    only_plugin_is(&proxy, Some("0.2.0"));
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
    let proxy = Proxy::start_volt(Place::Installed, AT_ONCE, false, |_| {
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
    while let Ok(rpc) = proxy
        .core
        .rx()
        .recv_timeout(Duration::from_secs(if has_stopped { 2 } else { 60 }))
    {
        let CoreRpc::Notification(rpc) = rpc else {
            continue;
        };
        match *rpc {
            CoreNotification::PublishDiagnostics { diagnostics, .. } => {
                left = diagnostics.diagnostics.len();
            }
            CoreNotification::ShowMessage { .. } => has_stopped = true,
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
    let proxy = Proxy::start_volt(Place::ExtraPath, AT_ONCE, false, |_| volt(""));
    proxy.wait_started();
    proxy.turn_off_and_on();
    proxy.volts.remove_volt(proxy.volt.clone());
    let told = proxy.told();
    assert!(told.contains("did not install"), "{told}");
    assert!(proxy.volt.dir.as_ref().unwrap().join("volt.toml").exists());
    // One that does not run would start.
    proxy.volts.enable_volt(proxy.volt.info());
    assert_eq!(proxy.told_within(2), None, "it has run on");
}

#[test]
fn of_a_linked_plugin_only_the_link_is_uninstalled() {
    if !is_alone("of_a_linked_plugin_only_the_link_is_uninstalled") {
        return;
    }
    let proxy = Proxy::start_volt(Place::Linked, AT_ONCE, false, |_| volt(""));
    proxy.wait_started();
    proxy.turn_off_and_on();
    let own = proxy.volt.dir.clone().unwrap();
    let linked = Directory::plugins_directory().unwrap().join("linked");
    proxy.volts.remove_volt(proxy.volt.clone());
    assert_eq!(proxy.told(), "removed");
    assert!(linked.symlink_metadata().is_err(), "the link is gone");
    assert!(own.join("volt.toml").exists());

    // An update takes the place of the link, not of what it leads to.
    let place = Directory::plugins_directory().unwrap().join("test.volt");
    link(&own, &place);
    serve(next_version(&proxy.volt), || {});
    install_theme(proxy.volt.info(), Environment::inherited())()
        .unwrap()
        .unwrap();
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
}

/// A folder whose plugins and servers a test gives their notifications itself.
struct Folder {
    plugins: Shared,
    servers: ServersOfFolder,
}

impl Folder {
    fn new() -> Self {
        let rpc = ServersRpc::new(CoreRpcHandler::new(), Environment::inherited());
        let (plugin_rpc, messages) =
            PluginsRpc::new(rpc.clone(), events::Sender::default());
        let plugins = Shared(Arc::new(Mutex::new(PluginCatalog {
            workspace: None,
            plugin_rpc,
            messages,
            plugin_configurations: HashMap::new(),
            unactivated_volts: HashMap::new(),
            active: HashMap::new(),
            idle: HashMap::new(),
            rest: Duration::from_secs(60),
            stopped: HashSet::new(),
            removed: HashSet::new(),
            installing: HashMap::new(),
            installs: 0,
            without_files: HashSet::new(),
            known_languages: None,
            extra_plugin_paths: Vec::new(),
        })));
        let servers = ServersOfFolder::new(rpc, Box::new(plugins.clone()));
        Self { plugins, servers }
    }

    fn tell_plugins(&mut self, notification: PluginCatalogNotification) {
        let rpc = self.plugins.0.lock().plugin_rpc.clone();
        rpc.tell(notification);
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
fn one_uninstalled_while_it_takes_its_place_goes_again() {
    if !is_alone("one_uninstalled_while_it_takes_its_place_goes_again") {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    Directory::set_home(&home.path().join("home")).unwrap();
    let mut folder = Folder::new();
    let volt = installed_volt("0.2.0");
    let place = volt.dir.clone().unwrap();
    // The install it is of is no longer known, as the uninstall came after its fetch.
    folder.tell_plugins(PluginCatalogNotification::VoltInPlace(
        volt.info(),
        1,
        Ok(volt),
    ));
    for _ in 0..100 {
        if !place.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(!place.exists());
}

#[test]
fn a_dropped_update_is_not_told_once_another_goes_on() {
    if !is_alone("a_dropped_update_is_not_told_once_another_goes_on") {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    Directory::set_home(&home.path().join("home")).unwrap();
    let mut folder = Folder::new();
    let info = installed_volt("0.1.0").info();
    let mut news = folder.plugins.0.lock().plugin_rpc.news.subscribe();
    let mut told = |installing: Option<u64>| {
        folder.plugins.0.lock().installing = installing
            .map(|install| (info.id(), install))
            .into_iter()
            .collect();
        let dropped = PluginCatalogNotification::InstallDropped(info.clone());
        folder.tell_plugins(dropped);
        std::iter::from_fn(|| news.try_recv().ok()).count()
    };
    assert_eq!([told(Some(2)), told(None)], [0, 1]);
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
    let left = list(&Directory::plugins_directory().unwrap());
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

#[test]
fn a_theme_uninstalled_during_its_update_stays_away() {
    if !is_alone("a_theme_uninstalled_during_its_update_stays_away") {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    Directory::set_home(&folder.path().join("home")).unwrap();
    let volt = installed_volt("0.1.0");
    let (half, is_half) = std::sync::mpsc::channel();
    let (go_on, goes_on) = std::sync::mpsc::channel();
    serve(next_version(&volt), move || {
        half.send(()).unwrap();
        goes_on.recv().unwrap();
    });
    let update = thread::spawn(install_theme(volt.info(), Environment::inherited()));
    is_half.recv_timeout(Duration::from_secs(60)).unwrap();
    uninstall_theme(volt)().unwrap();
    go_on.send(()).unwrap();
    assert_eq!(update.join().unwrap().unwrap(), None);
    let left = list(&Directory::plugins_directory().unwrap());
    assert!(left.is_empty(), "{left:?}");
}

/// The catalog hears of a plugin when it has started, which can be after it was turned off.
#[test]
fn what_starts_after_it_was_turned_off_is_ended() {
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
    let stop = || PluginCatalogNotification::StopVolt(volt.info());
    let enable = || PluginCatalogNotification::EnableVolt(volt.info());
    let loaded = ServersNotification::PluginServerLoaded;

    // Turned off while it waits for its language, and before it was found.
    let found = || PluginCatalogNotification::UnactivatedVolts(vec![volt.clone()]);
    folder.tell_plugins(found());
    assert_eq!(folder.unactivated(), 1);
    folder.tell_plugins(stop());
    assert_eq!(folder.unactivated(), 0);
    folder.tell_plugins(found());
    assert_eq!(folder.unactivated(), 0);

    // Turned off while it starts.
    let (late, messages) = started(None);
    folder.tell(loaded(late));
    assert!(folder.servers.running().is_empty() && is_told_to_end(&messages));

    // Turned on again, with a server on its way when it is turned off and on.
    folder.tell_plugins(enable());
    let (first, first_messages) = started(None);
    let (server, server_messages) = started(Some(first.plugin_id));
    folder.tell(loaded(first));
    assert_eq!(folder.servers.running().len(), 1);
    folder.tell_plugins(stop());
    assert!(folder.servers.running().is_empty() && is_told_to_end(&first_messages));
    folder.tell_plugins(enable());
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
