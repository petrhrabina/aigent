//! How a plugin comes to its folder and goes from it.

use std::{
    fs::File,
    io::{Read, Seek, Write},
    path::{Component, Path, PathBuf},
    thread,
    time::Duration,
};

use anyhow::{Result, anyhow, ensure};
use lsp::VoltID;
use parking_lot::Mutex;
use paths::Directory;
use sha2::{Digest, Sha256};
use tar::Archive;
use tempfile::TempDir;

use crate::{error::Error, index::Entry, volt::VoltMetadata, wasi::load_volt};

/// The file in the folder of a plugin that says which archive it is from. It moves with the folder, so it
/// is always of what is there.
const CHECKSUM: &str = ".sha256";

/// The checksum of the archive that the plugin in the folder is from. `None` for one that came another way.
pub(crate) fn checksum_of(folder: &Path) -> Option<String> {
    match fs::read_to_string(folder.join(CHECKSUM)) {
        Ok(text) => Some(text.trim().to_string()),
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(%error, "the checksum of a plugin cannot be read");
            }
            None
        }
    }
}

/// A plugin that is whole, but not in its place yet. Dropped, it is gone.
pub struct FetchedVolt {
    pub id: VoltID,
    /// In the folder of plugins, since a rename stays on one volume. Its name begins with a dot,
    /// which no plugin's does.
    pub folder: TempDir,
}

impl FetchedVolt {
    /// Unpacks the archive, once it is sure that it is the one of the list.
    pub(crate) fn fetch(entry: &Entry, archive: &Path) -> Result<Self, Error> {
        let id = entry.id();
        let failed = |error| Error::not_installed(id.to_string(), error);
        let (fetched, mut file, hash) =
            Self::copy(id.clone(), archive).map_err(failed)?;
        if !hash.eq_ignore_ascii_case(&entry.sha256) {
            return Err(Error::WrongChecksum(id.to_string()));
        }
        let mut unpacked = || {
            file.rewind()?;
            unpack(&mut file, &fetched.new_folder())?;
            let volt = load_volt(&fetched.new_folder())?;
            ensure!(
                volt.id() == id && volt.version == entry.version,
                "it is {} {} inside",
                volt.id(),
                volt.version
            );
            fs::write(fetched.new_folder().join(CHECKSUM), &hash)?;
            Ok(())
        };
        unpacked().map_err(failed)?;
        Ok(fetched)
    }

    /// The folder for it, with a copy of the archive and its hash. What is unpacked is the copy, as the
    /// archive could be another one by then.
    fn copy(id: VoltID, archive: &Path) -> Result<(Self, File, String)> {
        let plugins = Directory::plugins_directory()?;
        remove_left_installs(&plugins);
        let folder = tempfile::Builder::new()
            .prefix(FETCHED)
            .tempdir_in(plugins)?;
        let mut from = fs::File::open(archive)?;
        let mut file = tempfile::tempfile_in(folder.path())?;
        let mut hash = Sha256::new();
        let mut part = vec![0; 1 << 16];
        loop {
            let read = from.read(&mut part)?;
            if read == 0 {
                break;
            }
            hash.update(&part[..read]);
            file.write_all(&part[..read])?;
        }
        let hash = format!("{:x}", hash.finalize());
        Ok((Self { id, folder }, file, hash))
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

/// Unpacks an archive `.tar.zst` into a new folder. One with an entry that would get out of it, by its path
/// or by a link, is refused as a whole.
fn unpack(archive: &mut File, folder: &Path) -> Result<()> {
    fs::create_dir(folder)?;
    let mut links = Vec::new();
    let mut archive = Archive::new(zstd::Decoder::new(archive)?);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let kind = entry.header().entry_type();
        let is_known = if kind.is_symlink() {
            links.push(path.clone());
            true
        } else if kind.is_hard_link() {
            entry.link_name()?.is_some_and(|to| is_inside(&to))
        } else {
            kind.is_file() || kind.is_dir()
        };
        // It writes through no link that leads out, and says `false` for what it has left out.
        ensure!(
            is_known && is_inside(&path) && entry.unpack_in(folder)?,
            "{} in its archive gets out of its folder",
            path.display()
        );
    }
    // A link can lead over others, so only the disk knows where it ends.
    let whole = folder.canonicalize()?;
    for link in links {
        let to = folder.join(&link).canonicalize();
        ensure!(
            to.is_ok_and(|to| to.starts_with(&whole)),
            "the link {} in its archive leads to no file of its folder",
            link.display()
        );
    }
    Ok(())
}

/// Whether the path goes nowhere above where it begins.
fn is_inside(path: &Path) -> bool {
    let mut depth = 0_usize;
    path.components().all(|part| match part {
        Component::Normal(_) => {
            depth += 1;
            true
        }
        Component::CurDir => true,
        Component::ParentDir => {
            let has_more = depth > 0;
            depth = depth.saturating_sub(1);
            has_more
        }
        Component::RootDir | Component::Prefix(_) => false,
    })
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
pub(crate) fn remove_installed(installed: &Path) -> std::io::Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_that_goes_above_where_it_begins_is_not_inside() {
        for (path, expected) in [
            ("a", true),
            ("./a/b", true),
            ("a/../b", true),
            ("a/b/../../c", true),
            ("..", false),
            ("a/../../b", false),
            ("a/../../a/b", false),
            ("/a", false),
        ] {
            assert_eq!(is_inside(Path::new(path)), expected, "{path}");
        }
    }

    /// Another window can have removed it just before.
    #[test]
    fn a_plugin_that_is_gone_is_removed() {
        let folder = tempfile::tempdir().unwrap();
        remove_installed(&folder.path().join("gone")).unwrap();
    }
}
