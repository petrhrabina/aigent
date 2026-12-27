use std::{
    env,
    fs::{self},
    path::PathBuf,
};

use anyhow::{Context, Result, anyhow};
use language::directory::Directory;
use serde::Deserialize;

use crate::tracing::*;

/// A release on GitHub.
#[derive(Clone, Deserialize)]
pub(crate) struct ReleaseInfo {
    tag_name: String,
    target_commitish: String,
    assets: Vec<ReleaseAsset>,
}

#[derive(Clone, Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: String,
}

fn get_github_api(url: &str) -> Result<String> {
    let user_agent = format!("Aigent/{}", language::meta::VERSION);
    let resp = proxy::get_url(url, Some(user_agent.as_str()))?;
    if !resp.status().is_success() {
        return Err(anyhow!(
            "get release info failed: {} {}",
            resp.status(),
            resp.text()?
        ));
    }

    Ok(resp.text()?)
}

pub(crate) fn find_grammar_release() -> Result<ReleaseInfo> {
    let releases: Vec<ReleaseInfo> = serde_json::from_str(&get_github_api(
        "https://api.github.com/repos/lapce/tree-sitter-grammars/releases?per_page=100",
    ).context("Failed to retrieve releases for tree-sitter-grammars")?)?;

    use language::meta::{RELEASE, ReleaseType, VERSION};

    let releases = releases
        .into_iter()
        .filter_map(|f| {
            if matches!(RELEASE, ReleaseType::Debug | ReleaseType::Nightly) {
                return Some(f);
            }

            let tag_name = if f.tag_name.starts_with('v') {
                f.tag_name.trim_start_matches('v')
            } else {
                f.tag_name.as_str()
            };

            use std::cmp::Ordering;

            use semver::Version;

            // A tag that is no version, such as nightly, is not the one looked for.
            let sv = Version::parse(tag_name).ok()?;
            let version = Version::parse(VERSION).ok()?;

            if matches!(sv.cmp_precedence(&version), Ordering::Equal) {
                Some(f)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();

    let Some(release) = releases.first() else {
        return Err(anyhow!("Couldn't find any release"));
    };

    Ok(release.to_owned())
}

pub(crate) fn fetch_grammars(release: &ReleaseInfo) -> Result<bool> {
    let dir = Directory::grammars_directory()
        .ok_or_else(|| anyhow!("can't get grammars directory"))?;

    let file_name = format!("grammars-{}-{}", env::consts::OS, env::consts::ARCH);

    let updated = download_release(dir, release, &file_name)?;

    trace!(TraceLevel::INFO, "Successfully downloaded grammars");

    Ok(updated)
}

pub(crate) fn fetch_queries(release: &ReleaseInfo) -> Result<bool> {
    let dir = Directory::queries_directory()
        .ok_or_else(|| anyhow!("can't get queries directory"))?;

    let file_name = "queries";

    let updated = download_release(dir, release, file_name)?;

    trace!(TraceLevel::INFO, "Successfully downloaded queries");

    Ok(updated)
}

fn download_release(
    dir: PathBuf,
    release: &ReleaseInfo,
    file_name: &str,
) -> Result<bool> {
    if !dir.exists() {
        fs::create_dir(&dir)?;
    }

    let current_version = match fs::read_to_string(dir.join("version")) {
        Ok(version) => version,
        // Nothing was downloaded yet.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => {
            tracing::warn!(
                "the version in {dir:?} could not be read, it is downloaded again: \
                 {err}"
            );
            String::new()
        }
    };
    let release_version = if release.tag_name == "nightly" {
        // The name of a branch can be shorter than a commit's.
        let commit = &release.target_commitish;
        format!("nightly-{}", commit.get(..7).unwrap_or(commit))
    } else {
        release.tag_name.clone()
    };

    if release_version == current_version {
        return Ok(false);
    }

    for asset in &release.assets {
        if asset.name.starts_with(file_name) {
            let mut resp = proxy::get_url(&asset.browser_download_url, None)?;
            if !resp.status().is_success() {
                return Err(anyhow!(
                    "download file error: {} {}",
                    resp.status(),
                    resp.text()?
                ));
            }

            let file = tempfile::tempfile()?;

            {
                use std::io::{Seek, Write};
                let file = &mut &file;
                resp.copy_to(file)?;
                file.flush()?;
                file.rewind()?;
            }

            if asset.name.ends_with(".zip") {
                let mut archive = zip::ZipArchive::new(file)?;
                archive.extract(&dir)?;
            } else if asset.name.ends_with(".tar.zst") {
                let mut archive =
                    tar::Archive::new(zstd::stream::read::Decoder::new(file)?);
                archive.unpack(&dir)?;
            } else {
                tracing::warn!(
                    "{} is not unpacked, its kind of archive is not known",
                    asset.name
                );
            }

            fs::write(dir.join("version"), &release_version)?;
        }
    }
    Ok(true)
}
