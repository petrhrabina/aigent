//! Whether the compiled program was made from the sources that are here now. `build.rs` asks, and a
//! test tries the answers.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

/// What `task sidecar:claude:build` writes by `shasum`: a sum and a path in each line.
pub(crate) const SUMS: &str = "dist/sources.sha256";

/// The files that the program is made of, in the folder `sidecar/claude` of the repository.
pub(crate) fn files(project: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = vec!["package.json".into(), "bun.lock".into()];

    for entry in fs::read_dir(project.join("src"))? {
        let name = PathBuf::from("src").join(entry?.file_name());

        if name.extension().is_some_and(|extension| extension == "ts") {
            files.push(name);
        }
    }

    Ok(files)
}

/// The first difference, `None` when the program is of these sources.
pub(crate) fn difference(project: &Path) -> io::Result<Option<String>> {
    let Ok(sums) = fs::read_to_string(project.join(SUMS)) else {
        return Ok(Some("it was not built yet".to_owned()));
    };
    let mut built: BTreeMap<&str, &str> = sums
        .lines()
        .filter_map(|line| line.split_once("  "))
        .map(|(sum, path)| (path, sum))
        .collect();

    for file in files(project)? {
        let sum = format!("{:x}", Sha256::digest(fs::read(project.join(&file))?));
        let name = file.to_string_lossy();

        if built.remove(name.as_ref()) != Some(sum.as_str()) {
            return Ok(Some(format!("{name} has changed since")));
        }
    }

    Ok(built
        .keys()
        .next()
        .map(|name| format!("{name} is gone since")))
}
