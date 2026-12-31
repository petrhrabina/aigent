//! How a plugin comes to its folder and goes from it.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::LazyLock,
    thread,
    time::Duration,
};

use anyhow::{Result, anyhow};
use flate2::read::GzDecoder;
use parking_lot::Mutex;
use paths::Directory;
use process::Environment;
use rpc::{core::CoreRpcHandler, plugin::VoltID};
use tar::Archive;
use tempfile::TempDir;

use crate::{
    News, PluginsRpc,
    volt::{VoltInfo, VoltMetadata},
    wasi::load_volt,
};

/// The environment variable that names a test's own registry.
#[cfg(any(test, feature = "test-support"))]
pub const TEST_REGISTRY: &str = "LAPCE_TEST_REGISTRY";

fn registry() -> String {
    #[cfg(any(test, feature = "test-support"))]
    if let Ok(registry) = std::env::var(TEST_REGISTRY) {
        return registry;
    }
    "https://plugins.lapce.dev".to_string()
}

/// Gives what installs or updates the theme `volt`, for a thread of its own. That gives `None` if
/// the theme was uninstalled since, or is being installed once more.
pub fn install_theme(
    volt: VoltInfo,
    environment: Environment,
) -> impl FnOnce() -> Result<Option<VoltMetadata>> + Send {
    let id = volt.id();
    let word = say_of_theme(&id);
    move || {
        let fetched = FetchedVolt::fetch(&volt, &environment);
        let _alone = CHANGES_PLUGINS.lock();
        if LAST_WORDS.lock().get(&id) != Some(&word) {
            return Ok(None);
        }
        fetched?.put_in_place().map(Some)
    }
}

/// Gives what uninstalls the theme `volt`, for a thread of its own.
pub fn uninstall_theme(volt: VoltMetadata) -> impl FnOnce() -> Result<()> + Send {
    say_of_theme(&volt.id());
    move || {
        let _alone = CHANGES_PLUGINS.lock();
        remove_volt_folder(&volt)
    }
}

/// The number of the last install or uninstall of each theme, which do not go through the catalog.
static LAST_WORDS: LazyLock<Mutex<HashMap<VoltID, u64>>> =
    LazyLock::new(Default::default);

fn say_of_theme(id: &VoltID) -> u64 {
    let mut words = LAST_WORDS.lock();
    let word = words.entry(id.clone()).or_default();
    *word += 1;
    *word
}

/// A plugin from the registry that is whole, but not in its place yet. Dropped, it is gone.
pub struct FetchedVolt {
    pub id: VoltID,
    /// In the folder of plugins, since a rename stays on one volume. Its name begins with a dot,
    /// which no plugin's does.
    pub folder: TempDir,
}

impl FetchedVolt {
    pub(crate) fn fetch(volt: &VoltInfo, environment: &Environment) -> Result<Self> {
        let proxy = http_client::Proxy::of_user(|name| environment.text(name));
        let url = format!(
            "{}/api/v1/plugins/{}/{}/{}/download",
            registry(),
            volt.author,
            volt.name,
            volt.version
        );

        let resp = http_client::get_url(&url, None, proxy.as_ref())?;
        if !resp.status().is_success() {
            return Err(anyhow!("can't download plugin"));
        }

        // this is the s3 url
        let url = resp.text()?;

        let mut resp = http_client::get_url(&url, None, proxy.as_ref())?;
        if !resp.status().is_success() {
            return Err(anyhow!("can't download plugin"));
        }

        let is_zstd = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            == Some("application/zstd");

        let plugins = Directory::plugins_directory()?;
        remove_left_installs(&plugins);
        let fetched = Self {
            id: volt.id(),
            folder: tempfile::Builder::new()
                .prefix(FETCHED)
                .tempdir_in(plugins)?,
        };
        let new = fetched.new_folder();
        fs::create_dir(&new)?;
        if is_zstd {
            Archive::new(zstd::Decoder::new(&mut resp)?).unpack(&new)?;
        } else {
            Archive::new(GzDecoder::new(&mut resp)).unpack(&new)?;
        }
        load_volt(&new)?;
        Ok(fetched)
    }

    #[must_use]
    pub fn new_folder(&self) -> PathBuf {
        self.folder.path().join("new")
    }

    /// Takes the place of the version that is there, which has been stopped. If it cannot, that
    /// one stays as it is. The caller holds `CHANGES_PLUGINS`.
    ///
    /// # Errors
    ///
    /// Fails when the version that is there cannot be moved away or the new one cannot be moved in,
    /// and when its `volt.toml` cannot be read.
    pub fn put_in_place(self) -> Result<VoltMetadata> {
        let place = Directory::plugins_directory()?.join(self.id.to_string());
        let old = self.folder.path().join("old");
        // Of a link only the link is moved, and not the place where the plugin is developed.
        let is_there = place.symlink_metadata().is_ok();
        if is_there {
            try_for_five_seconds(|| fs::rename(&place, &old))?;
        }
        let new = self.new_folder();
        // What holds a folder for a moment, as a server that is still ending, is waited for.
        if let Err(err) = try_for_five_seconds(|| fs::rename(&new, &place)) {
            if is_there
                && let Err(back) = try_for_five_seconds(|| fs::rename(&old, &place))
            {
                // The error that is returned tells why the new version is not there.
                tracing::warn!(
                    "the old version of {} could not be put back to {place:?}: \
                     {back:#}",
                    self.id
                );
                let kept = self.folder.keep().join("old");
                return Err(not_put_back(&kept, &err));
            }
            return Err(err.into());
        }
        if let Err(err) = remove_installed(self.folder.path()) {
            tracing::error!("the old version of {} is left: {err}", self.id);
        }
        load_volt(&place)
    }
}

/// The place comes first, as the end of a long message is cut.
#[must_use]
pub fn not_put_back(kept: &Path, err: &std::io::Error) -> anyhow::Error {
    let kept = kept.display();
    anyhow!("the old version is in {kept}, and cannot be put back: {err}")
}

const FETCHED: &str = ".install-";

/// Removes what installs have left that a closed Lapce has cut short. One that is younger than a
/// day can still go on, in another window.
pub fn remove_left_installs(plugins: &Path) {
    const DAY: Duration = Duration::from_hours(24);
    let entries = match plugins.read_dir() {
        Ok(entries) => entries,
        // No plugin was installed yet, so nothing is left.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
        Err(err) => {
            tracing::warn!(
                "the folder of plugins {plugins:?} could not be read, what \
                 installs have left in it stays: {err:#}"
            );
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                tracing::warn!(
                    "an entry of the folder of plugins {plugins:?} could not be \
                     read and is skipped: {err:#}"
                );
                continue;
            }
        };
        // One whose age cannot be told is left, as a young one is.
        let is_old = || {
            let changed = entry.metadata().ok()?.modified().ok()?;
            Some(changed.elapsed().ok()? > DAY)
        };
        // The version from before, which could not be put back, is nowhere else.
        let has_both = ["old", "new"]
            .iter()
            .all(|name| entry.path().join(name).symlink_metadata().is_ok());
        if entry.file_name().to_string_lossy().starts_with(FETCHED)
            && !has_both
            && is_old() == Some(true)
            && let Err(err) = fs::remove_dir_all(entry.path())
        {
            tracing::warn!(
                "what an install has left in {} could not be removed: {err:#}",
                entry.path().display()
            );
        }
    }
}

/// Held by who changes what is in the folder of plugins.
pub(crate) static CHANGES_PLUGINS: Mutex<()> = Mutex::new(());

/// Uninstalls `volt`, which has been stopped, from its `installed` folder, and tells how that went.
pub(crate) fn remove_volt(
    plugins: &PluginsRpc,
    volt: &VoltMetadata,
    installed: Option<PathBuf>,
) -> bool {
    let _alone = CHANGES_PLUGINS.lock();
    let removed = installed.map_or(Ok(()), |installed| remove_installed(&installed));
    match &removed {
        Ok(()) => plugins.news.send(&News::Removed(volt.info())),
        Err(err) => tell_not_uninstalled(&plugins.servers.core_rpc, volt, err),
    }
    removed.is_ok()
}

pub(crate) fn tell_not_uninstalled(
    core_rpc: &CoreRpcHandler,
    volt: &VoltMetadata,
    err: &impl std::fmt::Display,
) {
    core_rpc.show_error(
        "Uninstall Plugin",
        format!("Could not uninstall {}: {err}", volt.display_name),
    );
}

/// Removes what Lapce has installed of `volt`, and nothing outside the folder of plugins.
fn remove_volt_folder(volt: &VoltMetadata) -> Result<()> {
    if let Some(installed) = installed_folder(volt)? {
        remove_installed(&installed)?;
    }
    Ok(())
}

/// The entry of the folder of plugins that `volt` is, `None` if its folder is gone already. An
/// error for a plugin that Lapce did not install.
pub(crate) fn installed_folder(volt: &VoltMetadata) -> Result<Option<PathBuf>> {
    let folder = volt.dir.as_ref().ok_or(anyhow!("it has no folder"))?;
    if !folder.exists() {
        return Ok(None);
    }
    // `folder` is where links lead to, which can be the place where a plugin is developed.
    Directory::plugins_directory()?
        .read_dir()?
        .filter_map(|entry| match entry {
            Ok(entry) => Some(entry.path()),
            Err(err) => {
                tracing::warn!(
                    "an entry of the folder of plugins could not be read and is \
                     skipped: {err:#}"
                );
                None
            }
        })
        // An entry that leads nowhere, as a broken link, is not the plugin's folder.
        .find(|path| path.canonicalize().is_ok_and(|path| path == *folder))
        .map(Some)
        .ok_or_else(|| {
            anyhow!("Aigent did not install it, it is in {}", folder.display())
        })
}

/// Removes `installed` from the folder of plugins, if it is there. Of a link only the link goes.
fn remove_installed(installed: &Path) -> std::io::Result<()> {
    try_for_five_seconds(|| match fs::remove_dir_all(installed) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        done => done,
    })
}

/// A change of a folder that something holds for a moment, as a server that is still ending.
fn try_for_five_seconds(
    change: impl Fn() -> std::io::Result<()>,
) -> std::io::Result<()> {
    // Only the error of the last try is returned: the earlier ones are why it tries again.
    for _ in 0..10 {
        if change().is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(500));
    }
    change()
}
