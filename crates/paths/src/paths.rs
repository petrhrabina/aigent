//! Where Aigent keeps its files: everything lies under one home folder, `~/.aigent`, or the one
//! that the variable `AIGENT_HOME` names.
//!
//! ```text
//! ~/.aigent/
//! ├── settings.toml      the settings
//! ├── keymap.toml        the keys
//! ├── pages/             templates of pages, those of a project in pages/projects/
//! ├── schema/            JSON Schemas: the kinds of data and what agents answer
//! ├── aigent.db          the database
//! ├── bin/               programs that Aigent carries inside, <name>/<version>/<name>
//! ├── logs/              the log of a run and problems.jsonl
//! ├── runs/              what the steps of a workflow said, <run>/<step>.jsonl
//! ├── plugins/           the plugins, a folder for each
//! ├── grammars/          the grammars of tree-sitter with their queries, a folder for each release
//! └── themes/            the themes
//! ```
//!
//! Only what something reads has a function here. The others come with their first reader.

use std::{
    env,
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// The variable that names another home folder. Empty, it is as if it was not set.
const HOME_VAR: &str = "AIGENT_HOME";

/// The home folder, once it was needed or set. It stays the same until the process ends.
static HOME: OnceLock<PathBuf> = OnceLock::new();

/// The folders and files of the application. What is a folder is made when it is asked for.
pub struct Directory {}

impl Directory {
    /// Makes `dir` the home folder of this process, whatever `AIGENT_HOME` says. An error once
    /// the home folder is in use.
    ///
    /// # Errors
    ///
    /// Fails when the home folder is in use already, or when the full path of `dir` is not known.
    pub fn set_home(dir: &Path) -> io::Result<()> {
        HOME.set(absolute(dir)?).map_err(|_| {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "the home folder cannot become \"{}\", it is in use",
                    dir.display()
                ),
            )
        })
    }

    /// The person's settings, a file that may not be there. Its folder is.
    ///
    /// # Errors
    ///
    /// Fails when the home folder is not known or cannot be made.
    pub fn settings_path() -> io::Result<PathBuf> {
        Ok(made(home()?)?.join("settings.toml"))
    }

    /// The keys of the person, a file that may not be there. Its folder is.
    ///
    /// # Errors
    ///
    /// Fails when the home folder is not known or cannot be made.
    pub fn keymap_path() -> io::Result<PathBuf> {
        Ok(made(home()?)?.join("keymap.toml"))
    }

    /// The database, a file that may not be there. Its folder is.
    ///
    /// # Errors
    ///
    /// Fails when the home folder is not known or cannot be made.
    pub fn database_path() -> io::Result<PathBuf> {
        Ok(made(home()?)?.join("aigent.db"))
    }

    /// The templates of pages of a workspace, `*.mdx`, also in folders of their own. Those of a project
    /// are in its folder [`PROJECT_PAGES`](Self::PROJECT_PAGES).
    ///
    /// # Errors
    ///
    /// Fails when the home folder is not known or the folder cannot be made.
    pub fn pages_directory() -> io::Result<PathBuf> {
        let pages = home()?.join("pages");
        made(pages.join(Self::PROJECT_PAGES))?;
        Ok(pages)
    }

    /// The name of the folder with the templates of a project.
    pub const PROJECT_PAGES: &str = "projects";

    /// The runs of workflows, a folder for each with what its steps said.
    ///
    /// # Errors
    ///
    /// Fails when the home folder is not known or the folder cannot be made.
    pub fn runs_directory() -> io::Result<PathBuf> {
        made(home()?.join("runs"))
    }

    /// The schemas of the kinds of records, `<kind>.json`.
    ///
    /// # Errors
    ///
    /// Fails when the home folder is not known or the folder cannot be made.
    pub fn schema_directory() -> io::Result<PathBuf> {
        made(home()?.join("schema"))
    }

    /// The log of each run, `run-<time>.jsonl`, and `problems.jsonl` of all runs.
    ///
    /// # Errors
    ///
    /// Fails when the home folder is not known or the folder cannot be made.
    pub fn logs_directory() -> io::Result<PathBuf> {
        made(home()?.join("logs"))
    }

    /// The programs that Aigent carries inside and unpacks, `<name>/<version>/<name>`. All tests
    /// share one folder: a program has tens of megabytes and is the same for each.
    ///
    /// # Errors
    ///
    /// Fails when the home folder is not known or the folder cannot be made.
    pub fn bin_directory() -> io::Result<PathBuf> {
        made(bin()?)
    }

    /// Each plugin has a folder there, with its `volt.toml` and its program.
    ///
    /// # Errors
    ///
    /// Fails when the home folder is not known or the folder cannot be made.
    pub fn plugins_directory() -> io::Result<PathBuf> {
        made(home()?.join("plugins"))
    }

    /// The grammars that were downloaded.
    ///
    /// # Errors
    ///
    /// Fails when the home folder is not known or the folder cannot be made.
    pub fn grammars_directory() -> io::Result<PathBuf> {
        made(home()?.join("grammars"))
    }

    /// The themes of the person, `*.json` in the format of gpui-kit.
    ///
    /// # Errors
    ///
    /// Fails when the home folder is not known or the folder cannot be made.
    pub fn themes_directory() -> io::Result<PathBuf> {
        made(home()?.join("themes"))
    }

    /// Where a test finds what was thrown away. `None` is the trash of the system, which no test may
    /// fill.
    ///
    /// # Errors
    ///
    /// Fails when the folder of the test cannot be made.
    pub fn trash_directory() -> io::Result<Option<PathBuf>> {
        test_trash()
    }
}

fn home() -> io::Result<PathBuf> {
    if let Some(home) = HOME.get() {
        return Ok(home.clone());
    }
    let home = home_from(env::var_os(HOME_VAR), user_home())?;
    Ok(HOME.get_or_init(|| home).clone())
}

/// The home folder by the value of `AIGENT_HOME` and the folder of the user.
fn home_from(var: Option<OsString>, user: Option<PathBuf>) -> io::Result<PathBuf> {
    if let Some(dir) = var.filter(|dir| !dir.is_empty()) {
        return absolute(Path::new(&dir));
    }
    user.filter(|user| !user.as_os_str().is_empty())
        .map(|user| user.join(".aigent"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "Aigent has no home folder: that of the user is not known and \
                     {HOME_VAR} is not set"
                ),
            )
        })
}

#[cfg(any(test, not(feature = "test-support")))]
fn user_home() -> Option<PathBuf> {
    env::home_dir()
}

/// None: a test that names no home folder gets an error, and not the files of the person.
#[cfg(all(feature = "test-support", not(test)))]
fn user_home() -> Option<PathBuf> {
    None
}

#[cfg(any(test, not(feature = "test-support")))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "it has the type of the one for tests below"
)]
fn test_trash() -> io::Result<Option<PathBuf>> {
    Ok(None)
}

#[cfg(all(feature = "test-support", not(test)))]
fn test_trash() -> io::Result<Option<PathBuf>> {
    Ok(Some(made(home()?.join("trash"))?))
}

#[cfg(any(test, not(feature = "test-support")))]
fn bin() -> io::Result<PathBuf> {
    Ok(home()?.join("bin"))
}

#[cfg(all(feature = "test-support", not(test)))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "it has the type of the real one above"
)]
fn bin() -> io::Result<PathBuf> {
    Ok(env::temp_dir().join("aigent-tests/bin"))
}

fn absolute(dir: &Path) -> io::Result<PathBuf> {
    std::path::absolute(dir).map_err(|err| {
        io::Error::new(
            err.kind(),
            format!(
                "the full path of the home folder \"{}\" is not known: {err}",
                dir.display()
            ),
        )
    })
}

fn made(dir: PathBuf) -> io::Result<PathBuf> {
    match fs::create_dir_all(&dir) {
        Ok(()) => Ok(dir),
        Err(err) => Err(io::Error::new(
            err.kind(),
            format!("the folder \"{}\" could not be made: {err}", dir.display()),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use process::Environment;

    /// Set for the children of [`in_child`]. Without it, as when somebody runs all the ignored
    /// tests, they would make the folders of the person.
    const CHILD: &str = "AIGENT_TEST_HOME_CHILD";

    fn is_child() -> bool {
        env::var_os(CHILD).is_some()
    }

    /// Everything there is a function for is in `home`, under its name in the layout.
    fn assert_all_is_in(home: &Path) {
        assert_eq!(
            Directory::settings_path().unwrap(),
            home.join("settings.toml")
        );
        assert_eq!(Directory::keymap_path().unwrap(), home.join("keymap.toml"));
        assert_eq!(Directory::database_path().unwrap(), home.join("aigent.db"));
        for (name, dir) in [
            ("pages", Directory::pages_directory()),
            ("runs", Directory::runs_directory()),
            ("schema", Directory::schema_directory()),
            ("logs", Directory::logs_directory()),
            ("plugins", Directory::plugins_directory()),
            ("grammars", Directory::grammars_directory()),
            ("themes", Directory::themes_directory()),
        ] {
            let dir = dir.unwrap();
            assert_eq!(dir, home.join(name));
            assert!(dir.is_dir(), "{dir:?} was not made");
        }
    }

    /// Runs the ignored test `name` in a process of its own, where `user` is the folder of the user and
    /// `var` the value of `AIGENT_HOME`.
    fn in_child(name: &str, var: Option<&Path>, user: &Path) {
        let program = env::current_exe().unwrap();
        let mut child = Environment::inherited().command(program);
        child
            .args(["--ignored", "--exact", &format!("tests::{name}")])
            .env(CHILD, "1")
            .env("HOME", user);
        match var {
            Some(dir) => child.env(HOME_VAR, dir),
            None => child.env_remove(HOME_VAR),
        };
        let output = child.output().unwrap();
        let said = String::from_utf8_lossy(&output.stdout);
        // With a wrong name no test runs, and that is a success too.
        assert!(
            output.status.success() && said.contains(" 1 passed;"),
            "{name} has not passed, {}:\n{said}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// The names in `folder`.
    fn names_in(folder: &Path) -> Vec<OsString> {
        let entries = folder.read_dir().unwrap();
        entries.map(|entry| entry.unwrap().file_name()).collect()
    }

    #[test]
    #[ignore = "it needs a process of its own, another test starts it"]
    fn child_with_the_default() {
        if !is_child() {
            return;
        }
        assert_all_is_in(&env::home_dir().unwrap().join(".aigent"));
        let late = Directory::set_home(&PathBuf::from("/late")).unwrap_err();
        assert_eq!(late.kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn all_is_in_the_folder_of_the_user() {
        let user = tempfile::tempdir().unwrap();
        in_child("child_with_the_default", None, user.path());
        assert_eq!(names_in(user.path()), [".aigent"]);
    }

    #[test]
    fn an_empty_variable_is_as_none() {
        let user = tempfile::tempdir().unwrap();
        in_child("child_with_the_default", Some(Path::new("")), user.path());
        assert_eq!(names_in(user.path()), [".aigent"]);
    }

    #[test]
    #[ignore = "it needs a process of its own, another test starts it"]
    fn child_with_the_variable() {
        if !is_child() {
            return;
        }
        assert_all_is_in(Path::new(&env::var_os(HOME_VAR).unwrap()));
    }

    #[test]
    fn all_is_in_the_folder_of_the_variable() {
        let user = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let home = home.path().join("made/anew");
        in_child("child_with_the_variable", Some(&home), user.path());
        assert_eq!(names_in(user.path()), [] as [std::ffi::OsString; 0]);
    }

    #[test]
    #[ignore = "it needs a process of its own, another test starts it"]
    fn child_with_a_set_folder() {
        if !is_child() {
            return;
        }
        let home = env::home_dir().unwrap().join("set");
        Directory::set_home(&home).unwrap();
        assert_all_is_in(&home);
    }

    #[test]
    fn a_set_folder_wins_over_the_variable() {
        let user = tempfile::tempdir().unwrap();
        let var = tempfile::tempdir().unwrap();
        in_child("child_with_a_set_folder", Some(var.path()), user.path());
        assert_eq!(names_in(user.path()), ["set"]);
        assert_eq!(names_in(var.path()), [] as [std::ffi::OsString; 0]);
    }

    #[test]
    fn without_a_folder_of_the_user_only_the_variable_helps() {
        for user in [None, Some(PathBuf::new())] {
            let told = home_from(Some(OsString::new()), user.clone()).unwrap_err();
            assert!(told.to_string().contains(HOME_VAR), "{told}");
            let home = home_from(Some("/other".into()), user).unwrap();
            assert_eq!(home, Path::new("/other"));
        }
    }

    #[test]
    fn a_relative_variable_counts_from_the_current_folder() {
        let home = home_from(Some("near".into()), None).unwrap();
        assert_eq!(home, env::current_dir().unwrap().join("near"));
    }

    #[test]
    fn a_folder_that_cannot_be_made_is_told() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let dir = file.path().join("plugins");
        let told = made(dir.clone()).unwrap_err().to_string();
        assert!(told.contains(&format!("{dir:?}")), "{told}");
    }
}
