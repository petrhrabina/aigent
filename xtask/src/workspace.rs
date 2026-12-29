//! The workspace's crates with their parsed sources.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

use crate::source::Source;

pub(crate) struct Workspace {
    pub(crate) root: PathBuf,
    pub(crate) crates: BTreeMap<String, Crate>,
}

pub(crate) struct Crate {
    pub(crate) name: String,
    /// The folder, from the workspace's root, as are all paths here.
    pub(crate) dir: PathBuf,
    /// The file of the library's root module.
    pub(crate) root: PathBuf,
    /// The crates of the workspace it needs to build, without those of its tests.
    pub(crate) deps: Vec<String>,
    /// The files of the library.
    pub(crate) library: Vec<Source>,
    /// The other files: binaries, tests, benches and examples, which see only its exports.
    pub(crate) others: Vec<Source>,
}

impl Workspace {
    pub(crate) fn read() -> Result<Self> {
        let output = Command::new("cargo")
            .args(["metadata", "--format-version", "1", "--no-deps"])
            .output()
            .context("cargo metadata")?;
        ensure!(
            output.status.success(),
            "cargo metadata: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Self::from_metadata(&serde_json::from_slice(&output.stdout)?)
    }

    fn from_metadata(metadata: &Value) -> Result<Self> {
        let root = PathBuf::from(text(&metadata["workspace_root"])?);
        let packages = list(&metadata["packages"])?;
        let names: Vec<&str> = packages
            .iter()
            .map(|package| text(&package["name"]))
            .collect::<Result<_>>()?;
        let mut crates = BTreeMap::new();
        for package in packages {
            let name = text(&package["name"])?;
            let Some(library) = list(&package["targets"])?.iter().find(|target| {
                target["kind"]
                    .as_array()
                    .is_some_and(|kinds| kinds.contains(&"lib".into()))
            }) else {
                bail!("{name} has no library");
            };
            let inside = |path: &Value| -> Result<PathBuf> {
                Ok(Path::new(text(path)?).strip_prefix(&root)?.to_path_buf())
            };
            let dir = inside(&package["manifest_path"])?
                .parent()
                .unwrap()
                .to_path_buf();
            let mut deps = Vec::new();
            for dependency in list(&package["dependencies"])? {
                let on = text(&dependency["name"])?;
                if dependency["kind"] != "dev"
                    && names.contains(&on)
                    && !deps.contains(&on.to_string())
                {
                    deps.push(on.to_string());
                }
            }
            let mut files = Vec::new();
            rust_files(&root, &dir, &mut files)?;
            let data = dir.join("data");
            files.retain(|file| !file.starts_with(&data));
            let (src, bin) = (dir.join("src"), dir.join("src/bin"));
            let (library_files, others): (Vec<_>, Vec<_>) =
                files.into_iter().partition(|file| {
                    file.starts_with(&src)
                        && !file.starts_with(&bin)
                        && *file != src.join("main.rs")
                });
            let read = |files: Vec<PathBuf>| -> Result<Vec<Source>> {
                files
                    .into_iter()
                    .map(|file| Source::read(&root, file))
                    .collect()
            };
            let made = Crate {
                name: name.to_string(),
                root: inside(&library["src_path"])?,
                dir,
                deps,
                library: read(library_files)?,
                others: read(others)?,
            };
            crates.insert(name.to_string(), made);
        }
        Ok(Self { root, crates })
    }

    /// `name` and the crates that need it, directly or not: what builds again when it changes.
    pub(crate) fn dependents(&self, name: &str) -> Vec<&Crate> {
        let mut found: Vec<&Crate> = self.crates.get(name).into_iter().collect();
        let mut at = 0;
        while at < found.len() {
            let on = &found[at].name;
            let users = self.crates.values().filter(|user| user.deps.contains(on));
            let new: Vec<_> = users
                .filter(|user| found.iter().all(|known| known.name != user.name))
                .collect();
            found.extend(new);
            at += 1;
        }
        found
    }
}

impl Crate {
    pub(crate) fn lines(&self) -> usize {
        self.library.iter().map(|source| source.lines).sum()
    }
}

fn text(value: &Value) -> Result<&str> {
    value.as_str().context("cargo metadata has another shape")
}

fn list(value: &Value) -> Result<&Vec<Value>> {
    value.as_array().context("cargo metadata has another shape")
}

/// The `.rs` files below `dir`, in order. Without the folder `data` of the crate: what is there is
/// read by the code, such as the files of the made-up workspaces of `mock_backend`.
fn rust_files(root: &Path, dir: &Path, into: &mut Vec<PathBuf>) -> Result<()> {
    let mut paths = Vec::new();
    for entry in root.join(dir).read_dir()? {
        let entry = entry?;
        paths.push((dir.join(entry.file_name()), entry.file_type()?.is_dir()));
    }
    paths.sort();
    for (path, is_dir) in paths {
        if is_dir {
            rust_files(root, &path, into)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            into.push(path);
        }
    }
    Ok(())
}
