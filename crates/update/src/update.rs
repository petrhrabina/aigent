use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
pub use app_types::update::{ReleaseAsset, ReleaseInfo};
use language::{directory::Directory, meta};

pub fn get_latest_release() -> Result<ReleaseInfo> {
    let url = match meta::RELEASE {
        meta::ReleaseType::Debug => {
            return Err(anyhow!("no release for debug"));
        }
        meta::ReleaseType::Nightly => {
            "https://api.github.com/repos/petrhrabina/aigent/releases/tags/nightly"
        }
        _ => "https://api.github.com/repos/petrhrabina/aigent/releases/latest",
    };

    let resp = proxy::get_url(url, Some("Aigent"))?;
    if !resp.status().is_success() {
        return Err(anyhow!(
            "get release info failed: {} {}",
            resp.status(),
            resp.text()?
        ));
    }
    let mut release: ReleaseInfo = serde_json::from_str(&resp.text()?)?;

    release.version = match release.tag_name.as_str() {
        "nightly" => format!(
            "{}+Nightly.{}",
            env!("CARGO_PKG_VERSION"),
            // The name of a branch can be shorter than a commit's.
            release
                .target_commitish
                .get(..7)
                .unwrap_or(&release.target_commitish)
        ),
        _ => release
            .tag_name
            .strip_prefix('v')
            .unwrap_or(&release.tag_name)
            .to_owned(),
    };

    Ok(release)
}

pub fn download_release(release: &ReleaseInfo) -> Result<PathBuf> {
    let dir =
        Directory::updates_directory().ok_or_else(|| anyhow!("no directory"))?;
    let name = match std::env::consts::OS {
        "macos" => "Aigent-macos.dmg",
        "linux" => match std::env::consts::ARCH {
            "aarch64" => "aigent-linux-arm64.tar.gz",
            "x86_64" => "aigent-linux-amd64.tar.gz",
            _ => return Err(anyhow!("arch not supported")),
        },
        _ => return Err(anyhow!("os not supported")),
    };
    let file_path = dir.join(name);

    for asset in &release.assets {
        if asset.name == name {
            let mut resp = proxy::get_url(&asset.browser_download_url, None)?;
            if !resp.status().is_success() {
                return Err(anyhow!(
                    "download file error: {} {}",
                    resp.status(),
                    resp.text()?
                ));
            }
            let mut out = std::fs::File::create(&file_path)?;
            resp.copy_to(&mut out)?;
            return Ok(file_path);
        }
    }

    Err(anyhow!("can't download release"))
}

#[cfg(target_os = "macos")]
pub fn extract(src: &Path, process_path: &Path) -> Result<PathBuf> {
    let info = dmg::Attach::new(src).with()?;
    let dest = process_path.parent().ok_or_else(|| anyhow!("no parent"))?;
    let dest = if dest.file_name().and_then(|s| s.to_str()) == Some("MacOS") {
        dest.parent().unwrap().parent().unwrap().parent().unwrap()
    } else {
        dest
    };
    let app = dest.join("Aigent.app");
    install(&app, |folder| {
        fs_extra::copy_items(
            &[info.mount_point.join("Aigent.app")],
            folder,
            &fs_extra::dir::CopyOptions {
                overwrite: true,
                skip_exist: false,
                buffer_size: 64000,
                copy_inside: true,
                content_only: false,
                depth: 0,
            },
        )?;
        Ok(folder.join("Aigent.app"))
    })?;
    Ok(app)
}

#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd"))]
pub fn extract(src: &Path, process_path: &Path) -> Result<PathBuf> {
    let tar_gz = std::fs::File::open(src)?;
    let tar = flate2::read::GzDecoder::new(tar_gz);
    let mut archive = tar::Archive::new(tar);
    let parent = src.parent().ok_or_else(|| anyhow::anyhow!("no parent"))?;
    archive.unpack(parent)?;
    install(process_path, |folder| {
        let new = folder.join("aigent");
        std::fs::copy(parent.join("Aigent").join("aigent"), &new)?;
        Ok(new)
    })?;
    Ok(process_path.to_path_buf())
}

/// Puts what `copy` makes in the folder it is given in the place of `installed`, a file or a
/// folder that is there. When it fails, `installed` is as it was.
///
/// The folder is beside `installed`: on one disk a rename is all it takes, so there is no copy
/// that could end half done.
fn install(
    installed: &Path,
    copy: impl FnOnce(&Path) -> Result<PathBuf>,
) -> Result<()> {
    let parent = installed.parent().ok_or_else(|| anyhow!("no parent"))?;
    let folder = parent.join(format!(".aigent-update-{}", std::process::id()));
    std::fs::create_dir(&folder)
        .with_context(|| format!("can't create {}", folder.display()))?;
    let old = folder.join("old");
    let result = copy(&folder)
        .context("can't copy the new version")
        .and_then(|new| exchange(installed, &new, &old));
    // The only copy of the old version is in the folder when it could not be put back.
    if installed.exists()
        && let Err(err) = std::fs::remove_dir_all(&folder)
    {
        tracing::warn!("{} is left behind: {err}", folder.display());
    }
    result
}

/// Moves `installed` to `old` and `new` to where it was.
fn exchange(installed: &Path, new: &Path, old: &Path) -> Result<()> {
    std::fs::rename(installed, old)
        .with_context(|| format!("can't move {} away", installed.display()))?;
    let Err(err) = std::fs::rename(new, installed) else {
        return Ok(());
    };
    match std::fs::rename(old, installed) {
        Ok(()) => Err(anyhow!("can't move the new version in: {err}")),
        Err(back) => Err(anyhow!(
            "can't move the new version in: {err}; the old one is at {}, it can't be \
             moved back: {back}",
            old.display()
        )),
    }
}

#[cfg(target_os = "macos")]
pub fn restart(path: &Path) -> Result<()> {
    use std::os::unix::process::CommandExt;
    // It comes back only when it failed.
    let err = std::process::Command::new("open")
        .arg("-n")
        .arg(path)
        .arg("--args")
        .arg("-n")
        .exec();
    Err(anyhow!("can't open {path:?}: {err}"))
}

#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd"))]
pub fn restart(path: &Path) -> Result<()> {
    use std::os::unix::process::CommandExt;
    // It comes back only when it failed.
    let err = std::process::Command::new(path).arg("-n").exec();
    Err(anyhow!("can't start {path:?}: {err}"))
}

pub fn cleanup() {
    // Nothing to do yet
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use anyhow::anyhow;

    use super::install;

    /// A folder with an app in it, which holds one file with the text `old`.
    fn with_an_app() -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        make_app(&folder.path().join("Aigent.app"), "old");
        folder
    }

    fn make_app(app: &Path, text: &str) {
        fs::create_dir(app).unwrap();
        fs::write(app.join("binary"), text).unwrap();
    }

    fn text(folder: &Path) -> String {
        fs::read_to_string(folder.join("Aigent.app/binary")).unwrap()
    }

    fn names(folder: &Path) -> Vec<String> {
        fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    #[test]
    fn the_new_version_takes_the_place_of_the_old() {
        let folder = with_an_app();
        let folder = folder.path();
        install(&folder.join("Aigent.app"), |copies| {
            make_app(&copies.join("Aigent.app"), "new");
            assert_eq!(text(folder), "old", "there while the new one is copied");
            Ok(copies.join("Aigent.app"))
        })
        .unwrap();
        assert_eq!(text(folder), "new");
        assert_eq!(names(folder), ["Aigent.app"], "nothing is left behind");
    }

    #[test]
    fn the_old_version_stays_when_the_copy_fails() {
        let folder = with_an_app();
        let folder = folder.path();
        let err = install(&folder.join("Aigent.app"), |copies| {
            make_app(&copies.join("Aigent.app"), "ne");
            Err(anyhow!("the disk is full"))
        })
        .unwrap_err();
        assert!(format!("{err:#}").contains("the disk is full"), "{err:#}");
        assert_eq!(text(folder), "old");
        assert_eq!(names(folder), ["Aigent.app"]);
    }

    #[test]
    fn the_old_version_comes_back_when_the_new_one_cannot_be_moved_in() {
        let folder = with_an_app();
        let folder = folder.path();
        install(&folder.join("Aigent.app"), |copies| {
            Ok(copies.join("not-there"))
        })
        .unwrap_err();
        assert_eq!(text(folder), "old");
        assert_eq!(names(folder), ["Aigent.app"]);
    }
}
