//! A release of grammars on the web, and its way to the disk.

use std::env;
use std::fs::File;
use std::io::{self, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use http_client::Proxy;
use process::Environment;
use sha2::{Digest, Sha256};

/// How long the download of one archive may take. A slow line is better than no colours.
const LIMIT: Duration = Duration::from_mins(10);

/// The start of the name of a folder that is not whole yet.
const PART: &str = ".part-";

/// A folder that was left by a process which has ended in the middle is older than this.
const ABANDONED: Duration = Duration::from_hours(1);

pub struct Release {
    pub name: &'static str,
    pub archives: Vec<Archive>,
    /// What the requests say of who makes them.
    pub user_agent: String,
    /// Has the proxy of the user, when there is one.
    pub environment: Environment,
}

/// An archive `.tar.zst`.
pub struct Archive {
    pub url: String,
    /// In hexadecimal digits.
    pub sha256: String,
}

impl Release {
    /// The release of Lapce that this version was tried with. A newer one is a change of this code: the
    /// queries of another one need not fit, and the hashes would not either.
    pub fn current(user_agent: impl Into<String>, environment: Environment) -> Self {
        const FROM: &str = "https://github.com/lapce/tree-sitter-grammars/releases/download/v0.4.5%2B1f9f9dd";
        let archive = |file: &str, sha256| Archive {
            url: format!("{FROM}/{file}"),
            sha256: String::from(sha256),
        };
        Self {
            name: "v0.4.5+1f9f9dd",
            archives: vec![
                archive(
                    "grammars-macos-aarch64.tar.zst",
                    "0b5263de53be0883bdc60fcbc2a9cabcef90c8b58466c97eacf687cc3673eedc",
                ),
                archive(
                    "queries.tar.zst",
                    "ce9364104fe91b9eb9b5963330b386d762cf1404e1d74ac32c0ca99965566806",
                ),
            ],
            user_agent: user_agent.into(),
            environment,
        }
    }

    /// Makes the folder with what is in the archives. It gets its name as the last thing, so it is
    /// either whole or not there.
    pub(crate) fn download(&self, folder: &Path) -> Result<()> {
        let parent = folder.parent().context("a release needs a folder")?;
        fs::create_dir_all(parent)?;
        remove_abandoned(parent);
        let part = tempfile::Builder::new().prefix(PART).tempdir_in(parent)?;
        let proxy = Proxy::of_user(|name| self.environment.text(name));
        for archive in &self.archives {
            let mut file = tempfile::tempfile_in(part.path())?;
            let mut hashed = Hashed {
                hash: Sha256::new(),
                file: &mut file,
            };
            http_client::download(
                &archive.url,
                &self.user_agent,
                proxy.as_ref(),
                LIMIT,
                &mut hashed,
            )
            .with_context(|| format!("{} was not downloaded", archive.url))?;
            let hash = format!("{:x}", hashed.hash.finalize());
            ensure!(
                hash == archive.sha256,
                "{} is another file than it should be",
                archive.url
            );
            file.rewind()?;
            unpack(file, part.path())
                .with_context(|| format!("{} was not unpacked", archive.url))?;
        }
        if let Err(error) = fs::rename(part.path(), folder) {
            // Another process of the application was faster.
            if !folder.is_dir() {
                bail!("{} was not made: {error}", folder.display());
            }
        }
        Ok(())
    }
}

/// Counts the hash of what it writes.
struct Hashed<'a> {
    hash: Sha256,
    file: &'a mut File,
}

impl Write for Hashed<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.file.write(bytes)?;
        self.hash.update(&bytes[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Takes the libraries and the queries out of the archive. The rest, such as the symbols for a
/// debugger, would only take place.
fn unpack(file: File, folder: &Path) -> Result<()> {
    let mut archive = tar::Archive::new(zstd::stream::read::Decoder::new(file)?);
    for entry in archive.entries()? {
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let Some(to) = place_of(&entry.path()?) else {
            continue;
        };
        let to = folder.join(to);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        entry.unpack(&to)?;
    }
    Ok(())
}

/// Where a file of an archive belongs in the folder of the release, `None` for one that is not used.
/// Only the last two parts of its path count, so none leads out of the folder.
fn place_of(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    let mut above = path.parent()?.components().rev();
    let inside = above.next().map(|it| it.as_os_str().to_str());
    match (name, inside) {
        ("highlights.scm" | "injections.scm", Some(Some(language)))
            if !language.contains("..") =>
        {
            Some(Path::new("queries").join(language).join(name))
        }
        (name, None | Some(Some(".")))
            if name.ends_with(env::consts::DLL_SUFFIX) =>
        {
            Some(name.into())
        }
        _ => None,
    }
}

fn remove_abandoned(parent: &Path) {
    let remove = || -> io::Result<()> {
        for entry in fs::read_dir(parent)? {
            let entry = entry?;
            let is_part = entry.file_name().to_string_lossy().starts_with(PART);
            let age = entry.metadata()?.modified()?.elapsed();
            if is_part && age.is_ok_and(|age| age > ABANDONED) {
                fs::remove_dir_all(entry.path())?;
            }
        }
        Ok(())
    };
    if let Err(error) = remove() {
        tracing::warn!(%error, "the rest of an older download was not removed");
    }
}
