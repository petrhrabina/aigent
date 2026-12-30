//! Worktrees over real repositories, next to the program `git` in a terminal.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use process::Environment;
use rpc::RpcError;

use super::{Found, Head, Loss, New, add, ignore, list, loss, remove};

/// A repository with one commit of `files`, each with its name as its text.
fn repository(files: &[&str]) -> (tempfile::TempDir, git2::Repository) {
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
fn commit_all(repo: &git2::Repository) {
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

/// Gives the test its own home folder and with it a trash.
fn own_trash() -> (tempfile::TempDir, PathBuf) {
    let home = tempfile::tempdir().unwrap();
    paths::Directory::set_home(home.path()).unwrap();
    let trash = home.path().join("trash");
    (home, trash)
}

/// The files in the trash with their texts, by the number of the throwing away.
fn in_trash(trash: &Path) -> Vec<(String, String)> {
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

/// A repository with one commit and a place for worktrees next to it.
struct World {
    _folders: [tempfile::TempDir; 2],
    repo: git2::Repository,
    main: PathBuf,
    beside: PathBuf,
}

fn world() -> World {
    let (folder, repo) = repository(&["a.txt", "b.txt"]);
    let beside = tempfile::tempdir().unwrap();
    World {
        main: folder.path().canonicalize().unwrap(),
        beside: beside.path().canonicalize().unwrap(),
        _folders: [folder, beside],
        repo,
    }
}

impl World {
    fn add(&self, branch: &str) -> PathBuf {
        let path = self.beside.join(branch);
        let new = New {
            branch,
            from: None,
            path: &path,
        };
        add(&self.main, new, &Environment::inherited()).unwrap();
        path
    }

    fn list(&self) -> Vec<Found> {
        list(&self.main).unwrap()
    }

    fn loss(&self, path: &Path) -> Loss {
        loss(&self.main, path).unwrap()
    }
}

/// What git says in a terminal.
fn git(folder: &Path, arguments: &[&str]) -> String {
    let mut command = Environment::inherited().command("git");
    for (name, _) in std::env::vars_os() {
        let is_of_hook = name.to_string_lossy().starts_with("GIT_")
            && !name.to_string_lossy().starts_with("GIT_CONFIG_");
        if is_of_hook {
            command.env_remove(name);
        }
    }
    let output = command
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .output()
        .unwrap();
    assert!(output.status.success(), "{arguments:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn refusal<T: std::fmt::Debug>(result: Result<T, RpcError>) -> String {
    let error = result.unwrap_err();
    assert_eq!(error.code, RpcError::REFUSED_BY_GIT, "{}", error.message);
    error.message
}

fn found(path: &Path, branch: &str) -> Found {
    Found {
        path: path.to_path_buf(),
        head: Head::Branch(branch.to_string()),
        is_missing: false,
        locked: None,
    }
}

#[test]
fn a_worktree_made_here_is_in_git_and_the_other_way_round() {
    let world = world();
    assert_eq!(world.list(), []);
    let ours = world.add("ours");
    let listed = git(&world.main, &["worktree", "list", "--porcelain"]);
    assert!(listed.contains(&format!("worktree {}\n", ours.display())));
    assert!(listed.contains("branch refs/heads/ours\n"), "{listed}");
    assert_eq!(fs::read_to_string(ours.join("a.txt")).unwrap(), "a.txt");

    let theirs = world.beside.join("theirs");
    let place = theirs.to_str().unwrap();
    git(&world.main, &["worktree", "add", "-b", "feature/x", place]);
    let expected = [found(&ours, "ours"), found(&theirs, "feature/x")];
    assert_eq!(world.list(), expected);
    // From a worktree the others are seen, and it itself is not one of them.
    assert_eq!(list(&ours).unwrap(), expected[1..]);

    git(&theirs, &["checkout", "--quiet", "--detach"]);
    git(
        &world.main,
        &["worktree", "lock", "--reason", "busy", place],
    );
    let commit = git(&world.main, &["rev-parse", "HEAD"]);
    let detached = Found {
        head: Head::Commit(commit.trim().to_string()),
        locked: Some("busy".into()),
        ..found(&theirs, "")
    };
    assert_eq!(world.list()[1], detached);

    git(&world.main, &["worktree", "unlock", place]);
    git(&world.main, &["worktree", "remove", place]);
    assert_eq!(world.list(), [found(&ours, "ours")]);
    // A folder that somebody has deleted is still known to git.
    fs::remove_dir_all(&ours).unwrap();
    assert!(world.list()[0].is_missing);

    let elsewhere = tempfile::tempdir().unwrap();
    assert_eq!(list(elsewhere.path()).unwrap(), []);
}

#[test]
fn a_branch_is_new_or_the_one_that_exists() {
    let world = world();
    let first = git(&world.main, &["rev-parse", "HEAD"]);
    fs::write(world.main.join("a.txt"), "second").unwrap();
    commit_all(&world.repo);
    let head = |path: &Path| git(path, &["rev-parse", "HEAD"]);
    let path = |name: &str| world.beside.join(name);
    let make = |branch: &str, from: Option<&str>, name: &str| {
        let path = path(name);
        let new = New {
            branch,
            from,
            path: &path,
        };
        add(&world.main, new, &Environment::inherited())
    };

    make("old", Some(first.trim()), "old").unwrap();
    assert_eq!(head(&path("old")), first);
    // One that exists is taken as it is, its commits are there.
    git(
        &world.main,
        &["worktree", "remove", path("old").to_str().unwrap()],
    );
    make("old", None, "again").unwrap();
    assert_eq!(head(&path("again")), first);

    let in_use = refusal(make("old", None, "third"));
    assert!(in_use.contains("old"), "{in_use}");
    assert!(!path("third").exists());
    assert!(refusal(make("old", Some("HEAD"), "third")).contains("exists already"));
    assert!(refusal(make("new", Some("nowhere"), "third")).contains("nowhere"));
    // It is a name for git, and no option of it.
    refusal(make("new", Some("--force"), "third"));
    for wrong in ["with space", "-f", "a..b"] {
        refusal(make(wrong, None, "third"));
    }
    assert!(refusal(make("new", None, "again")).contains("already exists"));
    assert_eq!(world.list().len(), 1);
    assert!(
        world
            .repo
            .find_branch("new", git2::BranchType::Local)
            .is_err()
    );

    let elsewhere = tempfile::tempdir().unwrap();
    let new = New {
        branch: "x",
        from: None,
        path: &path("x"),
    };
    assert!(
        refusal(add(elsewhere.path(), new, &Environment::inherited()))
            .contains("in no git repository")
    );
}

#[test]
fn a_branch_of_a_remote_repository_is_checked_out() {
    let world = world();
    let head = world.repo.head().unwrap().target().unwrap();
    let remote = world.main.to_str().unwrap();
    git(&world.main, &["remote", "add", "origin", remote]);
    let name = "refs/remotes/origin/theirs";
    world.repo.reference(name, head, false, "").unwrap();
    let path = world.add("theirs");
    let after = git(&path, &["rev-parse", "--abbrev-ref", "theirs@{upstream}"]);
    assert_eq!(after.trim(), "origin/theirs");
}

#[test]
fn the_hooks_run_and_one_that_fails_leaves_the_worktree() {
    let world = world();
    let hook = world.repo.path().join("hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\necho here > hook.txt\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let path = world.add("hooked");
    assert_eq!(fs::read_to_string(path.join("hook.txt")).unwrap(), "here\n");
    assert_eq!(world.list(), [found(&path, "hooked")]);
}

#[test]
fn a_clean_worktree_goes_and_its_branch_stays_until_it_is_asked_for() {
    let (_home, trash) = own_trash();
    let world = world();
    let has = |branch: &str| {
        let found = world.repo.find_branch(branch, git2::BranchType::Local);
        found.is_ok()
    };
    for (branch, with_branch) in [("stays", false), ("goes", true)] {
        let path = world.add(branch);
        let clean = Loss {
            branch: Some(branch.into()),
            ..Loss::default()
        };
        assert_eq!(world.loss(&path), clean);
        remove(
            &world.main,
            &path,
            &clean,
            with_branch,
            &Environment::inherited(),
        )
        .unwrap();
        assert!(!path.exists());
        assert_eq!(world.list(), []);
        assert_eq!(has(branch), !with_branch);
    }
    assert!(!trash.exists(), "there was nothing to keep");
}

#[test]
fn nothing_is_removed_that_the_user_has_not_agreed_to() {
    let (_home, trash) = own_trash();
    let world = world();
    fs::write(world.repo.path().join("info/exclude"), ".env\ntarget/\n").unwrap();
    let path = world.add("work");
    let clean = world.loss(&path);

    fs::write(path.join("a.txt"), "changed").unwrap();
    fs::remove_file(path.join("b.txt")).unwrap();
    fs::create_dir(path.join("sub")).unwrap();
    fs::write(path.join("sub/new.txt"), "new").unwrap();
    fs::write(path.join(".env"), "KEY=1").unwrap();
    fs::create_dir(path.join("target")).unwrap();
    fs::write(path.join("target/built"), "").unwrap();
    let changed = world.loss(&path);
    let names: Vec<_> = changed.files.iter().map(|(it, _)| it.as_str()).collect();
    assert_eq!(names, ["a.txt", "b.txt", "sub/new.txt"]);
    assert_eq!(changed.files[1].1, None, "it is deleted");
    assert_eq!(changed.ignored, [".env", "target/"]);

    let refused = |agreed: &Loss| {
        let said = refusal(remove(
            &world.main,
            &path,
            agreed,
            true,
            &Environment::inherited(),
        ));
        assert!(said.contains("changed meanwhile"), "{said}");
        assert_eq!(fs::read_to_string(path.join("a.txt")).unwrap(), "changed");
        assert_eq!(world.list().len(), 1);
    };
    refused(&clean);
    // The same file has another text than the one the user was told of.
    let file = fs::File::options()
        .append(true)
        .open(path.join("sub/new.txt"));
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(9);
    file.unwrap().set_modified(later).unwrap();
    refused(&changed);

    let now = world.loss(&path);
    remove(&world.main, &path, &now, false, &Environment::inherited()).unwrap();
    assert!(!path.exists());
    let texts: Vec<_> = in_trash(&trash).into_iter().map(|(_, it)| it).collect();
    for text in ["changed", "new", "KEY=1"] {
        assert!(texts.iter().any(|it| it == text), "{texts:?}");
    }
}

#[test]
fn commits_that_nothing_else_leads_to_are_named() {
    let (_home, _) = own_trash();
    let world = world();
    let path = world.add("work");
    let inside = git2::Repository::open(&path).unwrap();
    let before = world.loss(&path);
    assert_eq!(before.commits, [""; 0]);
    for text in ["1", "2"] {
        fs::write(path.join("a.txt"), text).unwrap();
        commit_all(&inside);
    }
    let loss = world.loss(&path);
    assert_eq!((loss.commits.len(), loss.files.len()), (2, 0));
    let said = refusal(remove(
        &world.main,
        &path,
        &before,
        true,
        &Environment::inherited(),
    ));
    assert!(said.contains("changed meanwhile"), "{said}");

    // A tag, or another branch, leads to them too.
    git(&path, &["tag", "kept"]);
    assert_eq!(world.loss(&path).commits, [""; 0]);
    git(&path, &["tag", "-d", "kept"]);

    // Without a branch they go with the worktree.
    git(&path, &["checkout", "--quiet", "--detach"]);
    fs::write(path.join("a.txt"), "3").unwrap();
    git(
        &path,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "--quiet",
            "--all",
            "--message=alone",
        ],
    );
    let loss = world.loss(&path);
    assert_eq!((loss.branch.as_deref(), loss.commits.len()), (None, 1));
    assert!(loss.commits[0].ends_with(" alone"), "{loss:?}");
    remove(&world.main, &path, &loss, true, &Environment::inherited()).unwrap();
    assert!(
        world
            .repo
            .find_branch("work", git2::BranchType::Local)
            .is_ok()
    );
}

#[test]
fn a_worktree_that_is_locked_or_holds_another_repository_stays() {
    let (_home, _) = own_trash();
    let world = world();
    let path = world.add("work");
    let place = path.to_str().unwrap();
    git(
        &world.main,
        &["worktree", "lock", "--reason", "an agent", place],
    );
    let locked = refusal(loss(&world.main, &path));
    assert!(locked.contains("locked (an agent)"), "{locked}");
    refusal(remove(
        &world.main,
        &path,
        &Loss::default(),
        false,
        &Environment::inherited(),
    ));
    git(&world.main, &["worktree", "unlock", place]);

    git2::Repository::init(path.join("inner")).unwrap();
    fs::write(path.join("inner/x.txt"), "").unwrap();
    let inner = refusal(loss(&world.main, &path));
    assert!(inner.contains("a repository of its own"), "{inner}");
    fs::remove_dir_all(path.join("inner")).unwrap();

    let nested = path.join("nested");
    let new = New {
        branch: "nested",
        from: None,
        path: &nested,
    };
    add(&world.main, new, &Environment::inherited()).unwrap();
    ignore(&world.main, &nested).unwrap();
    let outer = refusal(loss(&world.main, &path));
    assert!(
        outer.contains("Another worktree is in its folder"),
        "{outer}"
    );
    assert!(path.join("a.txt").exists());
}

#[test]
fn the_record_of_a_worktree_without_its_folder_can_go() {
    let world = world();
    let path = world.add("gone");
    let inside = git2::Repository::open(&path).unwrap();
    fs::write(path.join("a.txt"), "1").unwrap();
    commit_all(&inside);
    fs::remove_dir_all(&path).unwrap();
    let loss = world.loss(&path);
    assert_eq!((loss.files.len(), loss.commits.len()), (0, 1));
    remove(&world.main, &path, &loss, false, &Environment::inherited()).unwrap();
    assert_eq!(world.list(), []);
    assert!(
        world
            .repo
            .find_branch("gone", git2::BranchType::Local)
            .is_ok()
    );
    assert!(refusal(loss_again(&world, &path)).contains("knows nothing"));
}

fn loss_again(world: &World, path: &Path) -> Result<Loss, RpcError> {
    loss(&world.main, path)
}

#[test]
fn the_place_of_worktrees_in_the_main_folder_is_ignored_once() {
    let world = world();
    let place = world.main.join(".claude/worktrees");
    let exclude = world.repo.path().join("info/exclude");
    fs::write(&exclude, "*.log").unwrap();
    for _ in 0..2 {
        ignore(&world.main, &place).unwrap();
        let text = fs::read_to_string(&exclude).unwrap();
        assert_eq!(text, "*.log\n/.claude/worktrees/\n");
    }
    let path = place.join("inside");
    let new = New {
        branch: "inside",
        from: None,
        path: &path,
    };
    add(&world.main, new, &Environment::inherited()).unwrap();
    assert_eq!(git(&world.main, &["status", "--porcelain"]), "");
    // One that is elsewhere has nothing to do with it.
    ignore(&world.main, &world.beside).unwrap();
    assert_eq!(fs::read_to_string(&exclude).unwrap().lines().count(), 2);
}
