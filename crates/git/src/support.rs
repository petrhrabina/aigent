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
    forget_the_user();
    let folder = tempfile::tempdir().unwrap();
    let repo = git2::Repository::init(folder.path()).unwrap();
    let mut config = repo.config().unwrap();
    for (name, value) in [
        ("user.name", "Fixture"),
        ("user.email", "fixture@example.invalid"),
        ("core.autocrlf", "false"),
    ] {
        config.set_str(name, value).unwrap();
    }
    for file in files {
        let path = folder.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, file).unwrap();
    }
    commit_all(&repo);
    (folder, repo)
}

/// Hides the settings of who runs the tests from libgit2 and from the program git, and so do the variables that
/// git gives to a hook, as the tests can be run by one. Once for the process.
fn forget_the_user() {
    static IS_DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    IS_DONE.get_or_init(|| {
        use git2::{ConfigLevel, opts::set_search_path};
        let levels = [
            ConfigLevel::Global,
            ConfigLevel::XDG,
            ConfigLevel::System,
            ConfigLevel::ProgramData,
        ];
        for level in levels {
            #[expect(unsafe_code, reason = "libgit2 keeps the folders of the settings for the whole process, and git2 has no safe call to change them")]
            // SAFETY: no repository is open yet, and nextest runs each test in a process of its own.
            unsafe { set_search_path(level, "") }.unwrap();
        }
        let variables = ["NAME", "EMAIL", "DATE"]
            .iter()
            .flat_map(|what| ["AUTHOR", "COMMITTER"].map(|who| format!("GIT_{who}_{what}")));
        #[expect(unsafe_code, clippy::disallowed_methods, reason = "the code under test reads the environment of the process, and std has no safe way to change it")]
        // SAFETY: nextest runs each test in a process of its own, where no other thread reads it yet.
        unsafe {
            std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
            std::env::set_var("GIT_CONFIG_SYSTEM", "/dev/null");
            variables.for_each(|name| std::env::remove_var(name));
        }
    });
}

/// Commits all that is in the folder.
///
/// # Panics
///
/// Panics when git refuses it.
pub fn commit_all(repo: &git2::Repository) {
    let mut index = repo.index().unwrap();
    // The program git can have written it since.
    index.read(true).unwrap();
    let options = git2::IndexAddOption::DEFAULT;
    index.add_all(["*"], options, None).unwrap();
    index.write().unwrap();
    let files = index.write_tree().unwrap();
    let files = repo.find_tree(files).unwrap();

    let parent = match repo.head() {
        Ok(head) => Some(head.peel_to_commit().unwrap()),
        Err(error) if error.code() == git2::ErrorCode::UnbornBranch => None,
        Err(error) => panic!("{error}"),
    };
    let parents = Vec::from_iter(&parent);
    let who =
        git2::Signature::now("Committer", "committer@example.invalid").unwrap();
    let message = "Commit all";
    repo.commit(Some("HEAD"), &who, &who, message, &files, &parents)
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
    found.sort_unstable();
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
