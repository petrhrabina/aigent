use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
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
    std::fs::remove_dir_all(dest.join("Aigent.app"))?;
    fs_extra::copy_items(
        &[info.mount_point.join("Aigent.app")],
        dest,
        &fs_extra::dir::CopyOptions {
            overwrite: true,
            skip_exist: false,
            buffer_size: 64000,
            copy_inside: true,
            content_only: false,
            depth: 0,
        },
    )?;
    Ok(dest.join("Aigent.app"))
}

#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd"))]
pub fn extract(src: &Path, process_path: &Path) -> Result<PathBuf> {
    let tar_gz = std::fs::File::open(src)?;
    let tar = flate2::read::GzDecoder::new(tar_gz);
    let mut archive = tar::Archive::new(tar);
    let parent = src.parent().ok_or_else(|| anyhow::anyhow!("no parent"))?;
    archive.unpack(parent)?;
    std::fs::remove_file(process_path)?;
    std::fs::copy(parent.join("Aigent").join("aigent"), process_path)?;
    Ok(process_path.to_path_buf())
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
