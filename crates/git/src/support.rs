//! Repositories for the tests, also for those of the parts that work with one.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::path::{Path, PathBuf};

use crate::Error;

/// A repository with one commit of `files`, each with its name as its text. The settings of who runs the
/// tests do not count in it.
///
/// # Panics
///
/// Panics when it cannot be made.
#[must_use]
pub fn repository(files: &[&str]) -> (tempfile::TempDir, git2::Repository) {
    // The settings of who runs the tests are not to count.
    static ALONE: std::sync::Once = std::sync::Once::new();
    ALONE.call_once(|| {
        use git2::ConfigLevel::{Global, ProgramData, System, XDG};
        for level in [ProgramData, System, XDG, Global] {
            #[expect(unsafe_code, reason = "git2 has only this unsafe call for where it looks for the settings, as libgit2 keeps the answer for the whole process. The test has a process of its own")]
            // SAFETY: a test comes here before it opens a repository, which reads them.
            unsafe { git2::opts::set_search_path(level, "") }.unwrap();
        }
        for name in ["GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM"] {
            #[expect(unsafe_code, clippy::disallowed_methods, reason = "std has no safe way to change the environment of its process, which the code under test reads. nextest gives each test a process of its own")]
            // SAFETY: as above, and nextest gives each test a process of its own.
            unsafe { std::env::set_var(name, "/dev/null") };
        }
        for who in ["AUTHOR", "COMMITTER"] {
            for name in ["NAME", "EMAIL", "DATE"] {
                #[expect(unsafe_code, clippy::disallowed_methods, reason = "std has no safe way to change the environment of its process, which the code under test reads. nextest gives each test a process of its own")]
                // SAFETY: as above. git gives these to a hook, and the checks run from one.
                unsafe { std::env::remove_var(format!("GIT_{who}_{name}")) };
            }
        }
    });
    let folder = tempfile::tempdir().unwrap();
    let repo = git2::Repository::init(folder.path()).unwrap();
    let mut config = repo.config().unwrap();
    config.set_bool("core.autocrlf", false).unwrap();
    config.set_str("user.name", "Fixture").unwrap();
    config
        .set_str("user.email", "fixture@example.invalid")
        .unwrap();
    let mut index = repo.index().unwrap();
    for name in files {
        let path = folder.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, name).unwrap();
        index.add_path(Path::new(name)).unwrap();
    }
    index.write().unwrap();
    let tree = index.write_tree().unwrap();
    let signature = git2::Signature::now("Test", "test@example.invalid").unwrap();
    repo.commit(
        Some("HEAD"),
        &signature,
        &signature,
        "Files",
        &repo.find_tree(tree).unwrap(),
        &[],
    )
    .unwrap();
    (folder, repo)
}

/// Commits all that is in the folder.
///
/// # Panics
///
/// Panics when git refuses it.
pub fn commit_all(repo: &git2::Repository) {
    let mut index = repo.index().unwrap();
    index.read(true).unwrap();
    index.update_all(["*"], None).unwrap();
    let all = git2::IndexAddOption::DEFAULT;
    index.add_all(["*"], all, None).unwrap();
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let who = git2::Signature::now("Test", "test@example.invalid").unwrap();
    let head = repo.head().ok().map(|head| head.peel_to_commit().unwrap());
    let parents: Vec<_> = head.iter().collect();
    repo.commit(Some("HEAD"), &who, &who, "All", &tree, &parents)
        .unwrap();
}

/// Gives the test its own home folder and with it a trash, both removed with what is returned first.
///
/// # Panics
///
/// Panics when it cannot be made.
#[must_use]
pub fn own_trash() -> (tempfile::TempDir, PathBuf) {
    let home = tempfile::tempdir().unwrap();
    paths::Directory::set_home(home.path()).unwrap();
    let trash = home.path().join("trash");
    (home, trash)
}

/// The files in the trash with their texts, by the number of the throwing away.
///
/// # Panics
///
/// Panics when it cannot be read.
#[must_use]
pub fn in_trash(trash: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut folders = vec![trash.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() && !path.is_symlink() {
                folders.push(path);
                continue;
            }
            let name = path.strip_prefix(trash).unwrap().display().to_string();
            let text = match fs::read_link(&path) {
                Ok(target) => format!("-> {}", target.display()),
                Err(_) => fs::read_to_string(&path).unwrap(),
            };
            found.push((name, text));
        }
    }
    found.sort();
    found
}

/// All that git or the rules have said against it.
///
/// # Panics
///
/// Panics when it was not refused.
#[track_caller]
pub fn refusal<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result.unwrap_err() {
        Error::Refused { reason, said } => {
            said.map_or(reason, |said| said.to_string())
        }
        error => panic!("{error:?}"),
    }
}
