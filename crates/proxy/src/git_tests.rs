//! git in the proxy: what is told of a repository, the patches, and what changes it.

use std::{
    fs,
    os::unix::fs::{PermissionsExt as _, symlink},
    path::{Path, PathBuf},
};

use floem_rope::Rope;
use process::Environment;
use rpc::source_control::{
    FileDiff, FileDiffKind, LineChange, LineCounts, Operation, Patch, Staged,
};

use crate::git::{git_diff_new, git_get_remote_file_url};
use crate::git_patch::{Open, line_changes, patch};
use crate::git_write::{Refused, commit, stage, throw_away};

/// A repository with one commit of `files`, each with its name as its text.
pub(crate) fn repository(files: &[&str]) -> (tempfile::TempDir, git2::Repository) {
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

/// Repositories with a.txt and sub/a.txt committed, by what is opened of them: the folder
/// to open, the repository's folder as it is told from there, and what holds them.
pub(crate) fn opened()
-> Vec<(&'static str, PathBuf, PathBuf, Vec<tempfile::TempDir>)> {
    let files = ["a.txt", "sub/a.txt"];
    let mut opened = Vec::new();

    let (folder, _) = repository(&files);
    let root = folder.path().to_path_buf();
    opened.push(("the root", root.clone(), root, vec![folder]));

    let (folder, _) = repository(&files);
    let root = folder.path().to_path_buf();
    opened.push(("a folder", root.join("sub"), root, vec![folder]));

    let (folder, repo) = repository(&files);
    let beside = tempfile::tempdir().unwrap();
    let tree = beside.path().join("tree");
    repo.worktree("tree", &tree, None).unwrap();
    opened.push((
        "a folder of a worktree",
        tree.join("sub"),
        tree,
        vec![folder, beside],
    ));

    // As in a submodule, .git is a file that names the folder.
    let (folder, _) = repository(&files);
    let beside = tempfile::tempdir().unwrap();
    let git = beside.path().join("git");
    let root = folder.path().to_path_buf();
    fs::rename(root.join(".git"), &git).unwrap();
    fs::write(root.join(".git"), format!("gitdir: {}\n", git.display())).unwrap();
    opened.push((
        "a folder with .git elsewhere",
        root.join("sub"),
        root,
        vec![folder, beside],
    ));

    {
        let (folder, _) = repository(&files);
        let beside = tempfile::tempdir().unwrap();
        let link = beside.path().join("link");
        std::os::unix::fs::symlink(folder.path(), &link).unwrap();
        opened.push((
            "a folder in a link to the root",
            link.join("sub"),
            link,
            vec![folder, beside],
        ));

        let (folder, _) = repository(&files);
        let beside = tempfile::tempdir().unwrap();
        let link = beside.path().join("sub");
        std::os::unix::fs::symlink(folder.path().join("sub"), &link).unwrap();
        let root = folder.path().canonicalize().unwrap();
        opened.push(("a link to a folder", link, root, vec![folder, beside]));
    }
    opened
}

/// The path that `folder`, opened, has for the repository's `file`.
fn told(folder: &Path, root: &Path, file: &str) -> PathBuf {
    match file.strip_prefix("sub/") {
        Some(file) if folder.ends_with("sub") => folder.join(file),
        _ => root.join(file),
    }
}

#[test]
fn changes_go_by_their_own_paths_whatever_is_opened_of_the_repository() {
    for (what, folder, root, _held) in opened() {
        fs::write(root.join("a.txt"), "changed").unwrap();
        fs::write(root.join("new.txt"), "new").unwrap();
        fs::remove_file(root.join("sub/a.txt")).unwrap();
        fs::write(root.join("sub/new.txt"), "new").unwrap();
        let told = |file| told(&folder, &root, file);
        let mut wanted = vec![
            FileDiff::Modified(told("a.txt")),
            FileDiff::Added(told("new.txt")),
            FileDiff::Deleted(told("sub/a.txt")),
            FileDiff::Added(told("sub/new.txt")),
        ];
        wanted.sort_by_key(|diff| diff.path().clone());
        assert_eq!(git_diff_new(&folder).unwrap().diffs, wanted, "{what}");
    }
}

#[test]
fn the_remote_url_of_a_file_has_its_path_in_the_repository() {
    let (folder, repo) = repository(&["sub/a.txt"]);
    let branch = repo.head().unwrap().shorthand().unwrap().to_string();
    repo.remote("origin", "https://example.invalid/someone/project.git")
        .unwrap();
    let mut config = repo.config().unwrap();
    config
        .set_str(&format!("branch.{branch}.remote"), "origin")
        .unwrap();
    let sub = folder.path().join("sub");
    let url = git_get_remote_file_url(&sub, &sub.join("a.txt")).unwrap();
    let commit = repo.head().unwrap().peel_to_commit().unwrap().id();
    assert_eq!(
        url,
        format!("https://example.invalid/someone/project/blob/{commit}/sub/a.txt")
    );
}

#[test]
fn the_changed_lines_are_counted() {
    let (folder, repo) = repository(&["a.txt", "moved.txt", "gone.txt"]);
    let count = || {
        let lines = git_diff_new(folder.path()).unwrap().lines;
        (lines.added, lines.removed)
    };
    assert_eq!(count(), (0, 0));
    // Each has its name as its only line.
    fs::write(folder.path().join("a.txt"), "a.txt\nmore\nlines\n").unwrap();
    fs::write(folder.path().join("new.txt"), "1\n2\n").unwrap();
    fs::remove_file(folder.path().join("gone.txt")).unwrap();
    assert_eq!(count(), (5, 2));
    let moved = folder.path().join("sub.txt");
    fs::rename(folder.path().join("moved.txt"), &moved).unwrap();
    assert_eq!(count(), (5, 2), "a move counts for nothing");
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("new.txt")).unwrap();
    index.write().unwrap();
    assert_eq!(count(), (5, 2), "nor does it matter what is staged");
}

#[test]
fn a_new_file_staged_and_then_deleted_is_not_renamed_to_itself() {
    let (folder, repo) = repository(&["kept.txt"]);
    let new = folder.path().join("new.txt");
    fs::write(&new, "new").unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("new.txt")).unwrap();
    index.write().unwrap();
    fs::remove_file(&new).unwrap();
    let diffs = git_diff_new(folder.path()).unwrap().diffs;
    assert!(
        diffs
            .iter()
            .all(|diff| diff.kind() != FileDiffKind::Renamed),
        "{diffs:?}"
    );
}

/// Renames `old` to `new` on the disk and stages `new`, and the loss of `old` if `both`.
fn rename(repo: &git2::Repository, old: &str, new: &str, both: bool) {
    let root = repo.workdir().unwrap();
    fs::rename(root.join(old), root.join(new)).unwrap();
    let mut index = repo.index().unwrap();
    index.read(true).unwrap();
    // Where git ignores case, a removal after it would take `new` for `old`.
    if both {
        index.remove_path(Path::new(old)).unwrap();
    }
    index.add_path(Path::new(new)).unwrap();
    index.write().unwrap();
}

#[test]
fn a_file_renamed_and_edited_is_one_change() {
    let text = "one line of the text\n".repeat(20);
    let edited = format!("{text}and another\n");
    for (what, both, staged_text, on_disk) in [
        ("edited after it", true, &text, &edited),
        (
            "edited after it, the old file's loss not staged",
            false,
            &text,
            &edited,
        ),
        ("staged with its edit", true, &edited, &edited),
        ("edited again", true, &edited, &text),
    ] {
        let (folder, repo) = repository(&["old.txt"]);
        let root = folder.path();
        let (old, new) = (root.join("old.txt"), root.join("new.txt"));
        fs::write(&old, &text).unwrap();
        commit_all(&repo);
        fs::write(&old, staged_text).unwrap();
        rename(&repo, "old.txt", "new.txt", both);
        fs::write(&new, on_disk).unwrap();
        assert_eq!(
            git_diff_new(root).unwrap().diffs,
            [FileDiff::Renamed {
                old,
                new,
                edited: true
            }],
            "{what}"
        );
    }
}

/// A repository with `count` files of 20 lines in `old`, moved to `new` and staged there, those
/// that `edited` picks with another line.
fn moved_folder(
    count: usize,
    edited: impl Fn(usize) -> bool,
) -> (tempfile::TempDir, git2::Repository) {
    let (folder, repo) = repository(&["kept.txt"]);
    let root = folder.path();
    let text = |i: usize| format!("a line of file {i}\n").repeat(20);
    fs::create_dir(root.join("old")).unwrap();
    for i in 0..count {
        let path = root.join(format!("old/{i}.txt"));
        fs::write(&path, text(i)).unwrap();
    }
    commit_all(&repo);
    fs::rename(root.join("old"), root.join("new")).unwrap();
    for i in (0..count).filter(|i| edited(*i)) {
        let path = root.join(format!("new/{i}.txt"));
        fs::write(path, text(i) + "and another\n").unwrap();
    }
    let mut index = repo.index().unwrap();
    index.read(true).unwrap();
    index.remove_dir(Path::new("old"), 0).unwrap();
    for i in 0..count {
        index.add_path(Path::new(&format!("new/{i}.txt"))).unwrap();
    }
    index.write().unwrap();
    drop(index);
    (folder, repo)
}

#[test]
fn an_edited_file_is_found_in_a_large_folder_that_was_moved() {
    // libgit2 gives up at 1,000 old files a new one.
    let (folder, _repo) = moved_folder(1_100, |i| i == 999);
    let diffs = git_diff_new(folder.path()).unwrap().diffs;
    assert_eq!(diffs.len(), 1_100);
    for diff in diffs {
        let name = diff.path().file_name().unwrap().to_owned();
        assert_eq!(
            diff,
            FileDiff::Renamed {
                old: folder.path().join("old").join(&name),
                new: folder.path().join("new").join(&name),
                edited: name == "999.txt",
            }
        );
    }
}

#[test]
fn too_many_new_and_deleted_files_are_not_compared() {
    let (folder, _repo) = moved_folder(250, |_| true);
    let diffs = git_diff_new(folder.path()).unwrap().diffs;
    assert_eq!(diffs.len(), 500);
}

#[test]
fn two_new_files_are_not_both_the_one_that_was_renamed() {
    let (folder, repo) = repository(&["old.txt"]);
    let root = folder.path();
    fs::copy(root.join("old.txt"), root.join("copy.txt")).unwrap();
    rename(&repo, "old.txt", "new.txt", true);
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("copy.txt")).unwrap();
    index.write().unwrap();
    assert_eq!(
        git_diff_new(root).unwrap().diffs,
        [
            FileDiff::Renamed {
                old: root.join("old.txt"),
                new: root.join("copy.txt"),
                edited: false,
            },
            FileDiff::Added(root.join("new.txt")),
        ]
    );
}

#[test]
fn staged_changes_stay_listed_where_git_lacks_an_old_text() {
    let (folder, repo) = repository(&["old.txt", "staged.txt"]);
    let root = folder.path();
    let blob = repo.index().unwrap().get_path(Path::new("old.txt"), 0);
    let id = blob.unwrap().id.to_string();
    fs::write(root.join("old.txt"), "old.txt and more").unwrap();
    fs::write(root.join("staged.txt"), "staged").unwrap();
    rename(&repo, "old.txt", "new.txt", true);
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("staged.txt")).unwrap();
    index.write().unwrap();
    let object = repo.path().join("objects").join(&id[..2]).join(&id[2..]);
    fs::rename(object, root.join("kept")).unwrap();
    fs::remove_file(root.join("kept")).unwrap();
    assert_eq!(
        git_diff_new(root).unwrap().diffs,
        [
            FileDiff::Added(root.join("new.txt")),
            FileDiff::Deleted(root.join("old.txt")),
            FileDiff::Modified(root.join("staged.txt")),
        ]
    );
}

#[test]
fn a_new_file_unlike_the_deleted_one_is_not_that_renamed() {
    let (folder, repo) = repository(&["old.txt"]);
    let root = folder.path();
    fs::write(root.join("old.txt"), "another text altogether\n".repeat(9)).unwrap();
    rename(&repo, "old.txt", "new.txt", true);
    assert_eq!(
        git_diff_new(root).unwrap().diffs,
        [
            FileDiff::Added(root.join("new.txt")),
            FileDiff::Deleted(root.join("old.txt")),
        ]
    );
}

/// Commits all that is in the folder.
pub(crate) fn commit_all(repo: &git2::Repository) {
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

/// The changed files by their names in the folder, with the first letter of the change and how much of
/// it is staged.
fn listed(folder: &Path) -> Vec<String> {
    let known = git_diff_new(folder).unwrap();
    assert_eq!(known.diffs.len(), known.states.len());
    let all = known.diffs.iter().zip(&known.states);
    all.map(|(diff, state)| {
        let kind = &format!("{:?}", diff.kind())[..1];
        let staged = match state.staged {
            Staged::No => "",
            Staged::Partly => " partly",
            Staged::Yes => " staged",
        };
        let name = diff.path().strip_prefix(folder).unwrap().display();
        format!("{kind} {name}{staged}")
    })
    .collect()
}

/// The files of the last commit.
fn committed(repo: &git2::Repository) -> Vec<String> {
    let tree = repo.head().unwrap().peel_to_tree().unwrap();
    let mut names = Vec::new();
    tree.walk(git2::TreeWalkMode::PreOrder, |folder, entry| {
        if entry.kind() == Some(git2::ObjectType::Blob) {
            names.push(format!("{folder}{}", entry.name().unwrap()));
        }
        git2::TreeWalkResult::Ok
    })
    .unwrap();
    names
}

fn set(repo: &git2::Repository, name: &str, value: &str) {
    repo.config().unwrap().set_str(name, value).unwrap();
}

fn hook(repo: &git2::Repository, name: &str, script: &str) {
    let path = repo.path().join("hooks").join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// What git or the rules have said against it.
#[track_caller]
fn refusal(result: anyhow::Result<()>) -> String {
    let error = result.unwrap_err();
    assert!(error.downcast_ref::<Refused>().is_some(), "{error:?}");
    format!("{error:#}")
}

/// Gives the test its own home folder and with it a trash.
pub(crate) fn own_trash() -> (tempfile::TempDir, PathBuf) {
    let home = tempfile::tempdir().unwrap();
    paths::Directory::set_home(home.path()).unwrap();
    let trash = home.path().join("trash");
    (home, trash)
}

/// The files in the trash with their texts, by the number of the throwing away.
pub(crate) fn in_trash(trash: &Path) -> Vec<(String, String)> {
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

// The list of changes

#[test]
fn a_file_is_one_change_with_its_lines_and_what_is_staged_of_it() {
    let files = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt"];
    let (folder, _repo) = repository(&files);
    let root = folder.path();
    let write = |name: &str, text: &str| fs::write(root.join(name), text).unwrap();
    let paths = |names: &[&str]| -> Vec<_> {
        names.iter().map(|name| root.join(name)).collect()
    };
    write("a.txt", "a.txt\n1\n");
    write("b.txt", "1\n");
    write("d.txt", "4\n");
    write("new.txt", "1\n2\n");
    write("gone.txt", "5\n");
    fs::remove_file(root.join("c.txt")).unwrap();
    let names = ["b.txt", "c.txt", "d.txt", "new.txt", "gone.txt"];
    stage(root, &paths(&names), true, &Environment::inherited()).unwrap();
    write("b.txt", "1\n2\n");
    write("new.txt", "1\n");
    fs::remove_file(root.join("d.txt")).unwrap();
    fs::remove_file(root.join("gone.txt")).unwrap();
    fs::remove_file(root.join("e.txt")).unwrap();
    symlink("a.txt", root.join("e.txt")).unwrap();
    fs::write(root.join("f.txt"), [0, 159, 146, 150]).unwrap();
    assert_eq!(
        listed(root),
        [
            "M a.txt",
            "M b.txt partly",
            "D c.txt staged",
            "D d.txt partly",
            "M e.txt",
            "M f.txt",
            "A gone.txt partly",
            "A new.txt partly",
        ]
    );
    let known = git_diff_new(root).unwrap();
    let lines = |name: &str| {
        let at = known
            .diffs
            .iter()
            .position(|it| it.path() == &root.join(name));
        known.states[at.unwrap()].lines
    };
    let count = |added, removed| Some(LineCounts { added, removed });
    assert_eq!(lines("a.txt"), count(2, 1));
    assert_eq!(lines("b.txt"), count(2, 1));
    assert_eq!(lines("c.txt"), count(0, 1));
    assert_eq!(lines("new.txt"), count(1, 0));
    assert_eq!(lines("f.txt"), None, "it is binary");
}

#[test]
fn a_renamed_file_that_is_gone_since_is_listed_once() {
    let (folder, repo) = repository(&["old.txt"]);
    rename(&repo, "old.txt", "new.txt", true);
    fs::remove_file(folder.path().join("new.txt")).unwrap();
    assert_eq!(
        listed(folder.path()),
        ["A new.txt partly", "D old.txt staged"]
    );
}

#[test]
fn a_renamed_file_has_only_the_lines_that_changed() {
    let (folder, repo) = repository(&["old.txt"]);
    let root = folder.path();
    let text = "one line of the text\n".repeat(20);
    fs::write(root.join("old.txt"), &text).unwrap();
    commit_all(&repo);
    fs::write(root.join("old.txt"), format!("{text}and another\n")).unwrap();
    rename(&repo, "old.txt", "new.txt", true);
    let known = git_diff_new(root).unwrap();
    assert_eq!(listed(root), ["R new.txt staged"]);
    let lines = LineCounts {
        added: 1,
        removed: 0,
    };
    assert_eq!(known.states[0].lines, Some(lines));
}

/// A repository whose branches `HEAD` and `other` both have changed a.txt, in the middle of a merge.
fn in_a_merge() -> (tempfile::TempDir, git2::Repository) {
    let (folder, repo) = repository(&["a.txt", "b.txt"]);
    let base = repo.head().unwrap().peel_to_commit().unwrap();
    repo.branch("other", &base, false).unwrap();
    let branch = repo.head().unwrap().name().unwrap().to_string();
    fs::write(folder.path().join("a.txt"), "ours\n").unwrap();
    commit_all(&repo);
    repo.set_head("refs/heads/other").unwrap();
    fs::write(folder.path().join("a.txt"), "theirs\n").unwrap();
    fs::write(folder.path().join("b.txt"), "theirs\n").unwrap();
    commit_all(&repo);
    let theirs = repo.head().unwrap().target().unwrap();
    repo.set_head(&branch).unwrap();
    let mut force = git2::build::CheckoutBuilder::new();
    repo.checkout_head(Some(force.force())).unwrap();
    let theirs = repo.find_annotated_commit(theirs).unwrap();
    repo.merge(&[&theirs], None, None).unwrap();
    drop(theirs);
    drop(base);
    (folder, repo)
}

#[test]
fn a_merge_is_told_and_ends_with_a_commit_of_the_solved_conflict() {
    let (folder, repo) = in_a_merge();
    let root = folder.path();
    let known = git_diff_new(root).unwrap();
    assert_eq!(known.operation, Some(Operation::Merge));
    assert_eq!(listed(root), ["C a.txt", "M b.txt staged"]);
    let of_a = patch(root, &known.diffs, Some(&root.join("a.txt")), &Open::new());
    assert!(of_a.unwrap().text.contains("+<<<<<<< "));

    // Neither git nor we take a file in which nobody has solved it.
    refusal(commit(root, "Merge", &Environment::inherited()));
    let a = [root.join("a.txt")];
    assert!(
        refusal(stage(root, &a, true, &Environment::inherited()))
            .contains("marks of a conflict")
    );
    fs::write(&a[0], "both\n").unwrap();
    stage(root, &a, true, &Environment::inherited()).unwrap();
    assert_eq!(listed(root), ["M a.txt staged", "M b.txt staged"]);
    commit(root, "Merge", &Environment::inherited()).unwrap();
    let head = repo.head().unwrap().peel_to_commit().unwrap();
    assert_eq!(head.parent_count(), 2);
    let known = git_diff_new(root).unwrap();
    assert_eq!((known.operation, known.diffs.len()), (None, 0));
}

// The patch

fn patch_of(folder: &Path, file: &str) -> Patch {
    let known = git_diff_new(folder).unwrap().diffs;
    patch(folder, &known, Some(&folder.join(file)), &Open::new()).unwrap()
}

#[test]
fn a_patch_has_the_whole_file_and_only_what_has_changed() {
    let (folder, repo) = repository(&["a.txt", "gone.txt", "old.txt", "run.sh"]);
    let root = folder.path();
    let lines = |changed: &str| {
        let lines = (1..=50).map(|line| match line {
            25 => format!("{changed}\n"),
            line => format!("{line}\n"),
        });
        lines.collect::<String>()
    };
    fs::write(root.join("a.txt"), lines("25")).unwrap();
    fs::write(root.join("old.txt"), lines("25")).unwrap();
    commit_all(&repo);
    fs::write(root.join("a.txt"), lines("new")).unwrap();
    fs::write(root.join("new.txt"), "1\n2").unwrap();
    fs::write(root.join("empty.txt"), "").unwrap();
    fs::remove_file(root.join("gone.txt")).unwrap();
    fs::rename(root.join("old.txt"), root.join("moved.txt")).unwrap();
    stage(
        root,
        &[root.join("old.txt"), root.join("moved.txt")],
        true,
        &Environment::inherited(),
    )
    .unwrap();
    fs::write(root.join("moved.txt"), lines("moved")).unwrap();
    fs::set_permissions(root.join("run.sh"), fs::Permissions::from_mode(0o755))
        .unwrap();

    let modified = patch_of(root, "a.txt");
    let text = &modified.text;
    assert!(text.contains("--- a/a.txt\n+++ b/a.txt\n@@ -1,50 +1,50 @@\n 1\n"));
    assert!(text.contains(" 24\n-25\n+new\n 26\n") && text.ends_with(" 50\n"));
    assert_eq!(modified.files[0].name, "a.txt");
    assert_eq!(modified.files[0].path, root.join("a.txt"));

    let has = |file: &str, parts: &[&str]| {
        let patch = patch_of(root, file);
        assert_eq!(patch.left_out, [], "{file}");
        for part in parts {
            assert!(
                patch.text.contains(part),
                "{file}: {part:?} in {}",
                patch.text
            );
        }
    };
    has(
        "new.txt",
        &[
            "new file mode 100644",
            "--- /dev/null",
            "+1\n+2\n\\ No newline at end of file",
        ],
    );
    has("empty.txt", &["new file mode 100644"]);
    has(
        "gone.txt",
        &["deleted file mode", "+++ /dev/null", "-gone.txt"],
    );
    has(
        "moved.txt",
        &["rename from old.txt", "rename to moved.txt", "-25\n+moved"],
    );
    has("run.sh", &["old mode 100644\nnew mode 100755"]);

    // All of them at once, in the order of the list.
    let known = git_diff_new(root).unwrap().diffs;
    let all = patch(root, &known, None, &Open::new()).unwrap();
    let names: Vec<_> = all.files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "a.txt",
            "empty.txt",
            "gone.txt",
            "moved.txt",
            "new.txt",
            "run.sh"
        ]
    );
    assert_eq!(all.text.matches("diff --git").count(), 6);
}

#[test]
fn a_patch_has_the_same_names_whatever_the_user_has_set_for_git() {
    let (folder, repo) = repository(&["a.txt"]);
    fs::write(folder.path().join("a.txt"), "changed").unwrap();
    for name in ["diff.mnemonicPrefix", "diff.noprefix"] {
        repo.config().unwrap().set_bool(name, true).unwrap();
        let patch = patch_of(folder.path(), "a.txt");
        assert!(patch.text.contains("--- a/a.txt\n+++ b/a.txt\n"), "{name}");
    }
}

#[test]
fn a_patch_writes_nothing_to_the_repository() {
    let (folder, repo) = repository(&["a.txt"]);
    fs::write(folder.path().join("a.txt"), "changed").unwrap();
    let count = || {
        let mut count = 0;
        repo.odb()
            .unwrap()
            .foreach(|_| {
                count += 1;
                true
            })
            .unwrap();
        count
    };
    let before = count();
    assert!(patch_of(folder.path(), "a.txt").text.contains("+changed"));
    assert_eq!(count(), before);
}

#[test]
fn a_patch_has_what_is_open_and_not_saved() {
    let (folder, _repo) = repository(&["a.txt", "b.txt"]);
    let root = folder.path();
    let a = root.join("a.txt");
    fs::write(&a, "saved\n").unwrap();
    let open = Open::from([(a.clone(), Rope::from("written\n"))]);
    let known = git_diff_new(root).unwrap().diffs;
    let text = patch(root, &known, Some(&a), &open).unwrap().text;
    assert!(
        text.contains("+written\n") && !text.contains("saved"),
        "{text}"
    );

    // Of a file that nobody has saved a change of, git says nothing yet.
    let b = root.join("b.txt");
    let open = Open::from([(b.clone(), Rope::from("written\n"))]);
    let text = patch(root, &known, Some(&b), &open).unwrap().text;
    assert!(text.contains("+written\n"));
    let text = patch(root, &known, Some(&b), &Open::new()).unwrap().text;
    assert_eq!(text, "", "it is as it was committed");
}

#[test]
fn a_patch_of_what_is_no_plain_text_says_what_it_is() {
    let (folder, repo) = repository(&["a.png", "file", "big.txt"]);
    let root = folder.path();
    let sub = git2::Repository::init(root.join("sub")).unwrap();
    commit_empty(&sub);
    symlink("one", root.join("link")).unwrap();
    add(&repo, "sub");
    commit_all(&repo);
    fs::write(root.join("a.png"), [0, 1, 2, 3]).unwrap();
    assert!(patch_of(root, "a.png").text.contains("Binary files"));

    fs::remove_file(root.join("link")).unwrap();
    symlink("two", root.join("link")).unwrap();
    let text = patch_of(root, "link").text;
    assert!(text.contains("-one\n") && text.contains("+two\n"), "{text}");
    // A link in the place of a file: git calls it a file deleted and another one added.
    fs::remove_file(root.join("file")).unwrap();
    symlink("one", root.join("file")).unwrap();
    let text = patch_of(root, "file").text;
    assert!(text.contains("deleted file mode 100644"), "{text}");
    assert!(text.contains("new file mode 120000"), "{text}");

    let first = sub.head().unwrap().target().unwrap();
    commit_empty(&sub);
    let second = sub.head().unwrap().target().unwrap();
    let text = patch_of(root, "sub").text;
    assert!(
        text.contains(&format!("-Subproject commit {first}")),
        "{text}"
    );
    assert!(
        text.contains(&format!("+Subproject commit {second}")),
        "{text}"
    );

    fs::File::create(root.join("big.txt"))
        .unwrap()
        .set_len(30 * 1024 * 1024)
        .unwrap();
    let big = patch_of(root, "big.txt");
    assert_eq!((big.text.as_str(), big.left_out.len()), ("", 1));
    assert_eq!(
        big.left_out[0].reason,
        "it has 30 MB and files over 20 MB are not compared"
    );
}

fn add(repo: &git2::Repository, path: &str) {
    let mut index = repo.index().unwrap();
    index.add_path(Path::new(path)).unwrap();
    index.write().unwrap();
}

fn commit_empty(repo: &git2::Repository) {
    let tree = repo.index().unwrap().write_tree().unwrap();
    let tree = repo.find_tree(tree).unwrap();
    let who = git2::Signature::now("Test", "test@example.invalid").unwrap();
    let head = repo.head().ok().map(|head| head.peel_to_commit().unwrap());
    let parents: Vec<_> = head.iter().collect();
    repo.commit(Some("HEAD"), &who, &who, "Sub", &tree, &parents)
        .unwrap();
}

#[test]
fn a_large_file_has_only_the_lines_around_its_changes() {
    let (folder, repo) = repository(&["a.txt"]);
    let root = folder.path();
    let text = "a line of a large file\n".repeat(200_000);
    fs::write(root.join("a.txt"), &text).unwrap();
    commit_all(&repo);
    fs::write(root.join("a.txt"), format!("{text}another\n")).unwrap();
    let text = patch_of(root, "a.txt").text;
    assert!(text.contains("@@ -199998,3 +199998,4 @@"), "{text}");
    assert_eq!(text.lines().filter(|it| it.starts_with(' ')).count(), 3);
}

#[test]
fn line_breaks_that_git_changes_by_itself_are_no_change() {
    for (attributes, is_same) in [("* text eol=crlf\n", true), ("", false)] {
        let (folder, repo) = repository(&["a.txt"]);
        let root = folder.path();
        fs::write(root.join("a.txt"), "1\n2\n").unwrap();
        fs::write(root.join(".gitattributes"), attributes).unwrap();
        commit_all(&repo);
        let a = root.join("a.txt");
        fs::write(&a, "1\r\n2\r\n3\r\n").unwrap();
        let text = patch_of(root, "a.txt").text;
        assert_eq!(text.contains("-1\n"), !is_same, "{text}");
        let changes =
            line_changes(root, &[], &a, Rope::from("1\r\n2\r\n3\r\n")).unwrap();
        let expected = if is_same { (2, 1, 0) } else { (0, 3, 2) };
        assert_eq!(changed_lines(&changes.unwrap()), [expected]);
    }
}

#[test]
fn a_patch_before_the_first_commit_and_from_a_part_of_the_repository() {
    // The settings of who runs the tests are not to count.
    drop(repository(&[]));
    let folder = tempfile::tempdir().unwrap();
    git2::Repository::init(folder.path()).unwrap();
    fs::write(folder.path().join("a.txt"), "a\n").unwrap();
    assert_eq!(listed(folder.path()), ["A a.txt"]);
    let text = patch_of(folder.path(), "a.txt").text;
    assert!(text.contains("new file mode") && text.contains("+a\n"));

    for (what, folder, root, _held) in opened() {
        fs::write(root.join("a.txt"), "changed\n").unwrap();
        fs::write(root.join("sub/a.txt"), "changed\n").unwrap();
        let known = git_diff_new(&folder).unwrap().diffs;
        let all = patch(&folder, &known, None, &Open::new()).unwrap();
        let files = all
            .files
            .iter()
            .map(|it| (it.name.as_str(), it.path.clone()));
        let expected = ["a.txt", "sub/a.txt"];
        let expected = expected.map(|name| (name, told(&folder, &root, name)));
        assert_eq!(files.collect::<Vec<_>>(), expected, "{what}");
    }
}

fn changed_lines(changes: &[LineChange]) -> Vec<(usize, usize, usize)> {
    let changes = changes.iter();
    changes.map(|it| (it.start, it.count, it.removed)).collect()
}

#[test]
fn the_changed_lines_of_an_open_file_have_their_places() {
    let (folder, repo) = repository(&["a.txt"]);
    let root = folder.path();
    let a = root.join("a.txt");
    fs::write(&a, "1\n2\n3\n4\n5\n").unwrap();
    fs::write(root.join(".gitignore"), "ignored.txt\n").unwrap();
    commit_all(&repo);
    let of = |path: &Path, text: &str| {
        let changes = line_changes(root, &[], path, Rope::from(text)).unwrap();
        changes.map(|changes| changed_lines(&changes))
    };
    let of_a = |text: &str| of(&a, text).unwrap();
    assert_eq!(of_a("1\n2\n3\n4\n5\n"), []);
    assert_eq!(of_a("1\nnew\n2\n3\n4\n5\n"), [(1, 1, 0)], "added");
    assert_eq!(of_a("1\ntwo\n3\n4\n5\n"), [(1, 1, 1)], "changed");
    assert_eq!(of_a("1\n3\n4\n5\n"), [(1, 0, 1)], "removed");
    assert_eq!(of_a("2\n3\n4\n"), [(0, 0, 1), (3, 0, 1)], "at both ends");
    assert_eq!(of_a("1\n2\n3\n4\n5"), [(4, 1, 1)], "without the last break");
    assert_eq!(of_a(""), [(0, 0, 5)]);

    // git knows nothing of the first two, and the last is all new.
    let elsewhere = tempfile::tempdir().unwrap();
    assert_eq!(of(&elsewhere.path().join("b.txt"), "b"), None);
    assert_eq!(of(&root.join("ignored.txt"), "b"), None);
    assert_eq!(of(&root.join("b.txt"), "b"), Some(vec![]));
    let none = line_changes(elsewhere.path(), &[], &a, Rope::from("b"));
    assert_eq!(none.unwrap(), None, "no repository");
}

// Staging and the commit

#[test]
fn a_commit_takes_what_is_staged_and_leaves_the_rest() {
    for (what, folder, root, _held) in opened() {
        let repo = git2::Repository::open(&root).unwrap();
        fs::write(root.join("a.txt"), "staged").unwrap();
        fs::write(root.join("new.txt"), "new").unwrap();
        fs::write(root.join("sub/new.txt"), "new").unwrap();
        fs::remove_file(root.join("sub/a.txt")).unwrap();
        let paths = ["a.txt", "sub/a.txt", "sub/new.txt"];
        let paths = paths.map(|name| told(&folder, &root, name));
        stage(&folder, &paths, true, &Environment::inherited()).unwrap();
        // It was written again since, that is not for this commit.
        fs::write(root.join("a.txt"), "later").unwrap();
        commit(
            &folder,
            "Changes\n\n# a line that is no comment\n",
            &Environment::inherited(),
        )
        .unwrap();
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        assert_eq!(
            head.message(),
            Ok("Changes\n\n# a line that is no comment\n")
        );
        assert_eq!(head.author().name(), Ok("Fixture"));
        assert_eq!(committed(&repo), ["a.txt", "sub/new.txt"], "{what}");
        let tree = head.tree().unwrap();
        let blob = tree.get_name("a.txt").unwrap().id();
        assert_eq!(repo.find_blob(blob).unwrap().content(), b"staged");
        let left = git_diff_new(&folder).unwrap().diffs;
        assert_eq!(
            left,
            [
                FileDiff::Modified(told(&folder, &root, "a.txt")),
                FileDiff::Added(told(&folder, &root, "new.txt")),
            ],
            "{what}"
        );
        assert!(
            refusal(commit(&folder, "Nothing", &Environment::inherited()))
                .contains("a.txt")
        );
    }
}

#[test]
fn names_that_look_like_patterns_are_names() {
    let (_home, _) = own_trash();
    let names = [
        "[id].txt", "*.txt", "?.txt", "a\\b.txt", ":(top)a", "#a", " a ",
    ];
    for name in names {
        let other = "i.txt";
        let (folder, _repo) = repository(&[name, other]);
        let root = folder.path();
        for file in [name, other] {
            fs::write(root.join(file), "changed").unwrap();
        }
        stage(root, &[root.join(name)], true, &Environment::inherited()).unwrap();
        let expected = |mark: &str| {
            let mut names = [format!("M {name}{mark}"), format!("M {other}")];
            names.sort_by_key(|it| it[2..].to_string());
            names
        };
        assert_eq!(listed(root), expected(" staged"));
        stage(root, &[root.join(name)], false, &Environment::inherited()).unwrap();
        assert_eq!(listed(root), expected(""));
        throw_away(root, &[root.join(name)], &Environment::inherited()).unwrap();
        assert_eq!(listed(root), [format!("M {other}")]);
    }
}

#[test]
fn a_rename_is_staged_and_taken_back_as_one() {
    let (folder, repo) = repository(&["old.txt", "kept.txt"]);
    let root = folder.path();
    fs::rename(root.join("old.txt"), root.join("new.txt")).unwrap();
    let both = [root.join("old.txt"), root.join("new.txt")];
    stage(root, &both, true, &Environment::inherited()).unwrap();
    assert_eq!(listed(root), ["R new.txt staged"]);
    // git does not know the old name any more, and that is no reason to refuse the new one.
    fs::write(root.join("new.txt"), "old.txt\n").unwrap();
    assert_eq!(listed(root), ["R new.txt partly"]);
    stage(root, &both, true, &Environment::inherited()).unwrap();
    assert_eq!(listed(root), ["R new.txt staged"]);
    stage(root, &both, false, &Environment::inherited()).unwrap();
    assert!(listed(root).iter().all(|it| !it.contains("staged")));
    stage(root, &both, true, &Environment::inherited()).unwrap();
    commit(root, "Rename", &Environment::inherited()).unwrap();
    assert_eq!(committed(&repo), ["kept.txt", "new.txt"]);
}

#[test]
fn a_rename_in_case_only_is_committed_and_thrown_away() {
    let (_home, _) = own_trash();
    let renamed = || {
        let (folder, repo) = repository(&["Old.txt", "kept.txt"]);
        set(&repo, "core.ignorecase", "true");
        let repo = git2::Repository::open(folder.path()).unwrap();
        rename(&repo, "Old.txt", "old.txt", true);
        (folder, repo)
    };
    let (folder, repo) = renamed();
    commit(folder.path(), "Case", &Environment::inherited()).unwrap();
    assert_eq!(committed(&repo), ["kept.txt", "old.txt"]);
    assert_eq!(git_diff_new(folder.path()).unwrap().diffs, []);

    let (folder, _repo) = renamed();
    let root = folder.path();
    throw_away(
        root,
        &[root.join("Old.txt"), root.join("old.txt")],
        &Environment::inherited(),
    )
    .unwrap();
    assert_eq!(git_diff_new(root).unwrap().diffs, []);
    let names: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|it| it.unwrap().file_name())
        .collect();
    assert!(names.contains(&"Old.txt".into()), "{names:?}");
}

#[test]
fn the_first_commit_and_one_without_a_branch() {
    drop(repository(&[]));
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let repo = git2::Repository::init(root).unwrap();
    set(&repo, "user.name", "Test");
    set(&repo, "user.email", "test@example.invalid");
    fs::write(root.join("a.txt"), "a").unwrap();
    let a = [root.join("a.txt")];
    stage(root, &a, true, &Environment::inherited()).unwrap();
    stage(root, &a, false, &Environment::inherited()).unwrap();
    assert_eq!(listed(root), ["A a.txt"]);
    stage(root, &a, true, &Environment::inherited()).unwrap();
    commit(root, "First", &Environment::inherited()).unwrap();
    let first = repo.head().unwrap().target().unwrap();
    assert_eq!(git_diff_new(root).unwrap().diffs, []);

    repo.set_head_detached(first).unwrap();
    let known = git_diff_new(root).unwrap();
    assert!(known.is_detached);
    assert_eq!(known.head, first.to_string()[..7]);
    fs::write(&a[0], "b").unwrap();
    stage(root, &a, true, &Environment::inherited()).unwrap();
    commit(root, "Second", &Environment::inherited()).unwrap();
    let second = repo.head().unwrap().peel_to_commit().unwrap();
    assert_eq!(second.parent_id(0).unwrap(), first);
}

#[test]
fn a_commit_without_a_name_is_refused_and_not_made_up() {
    let (folder, repo) = repository(&["a.txt"]);
    let mut config = repo.config().unwrap();
    config.remove("user.name").unwrap();
    config.remove("user.email").unwrap();
    fs::write(folder.path().join("a.txt"), "changed").unwrap();
    stage(
        folder.path(),
        &[folder.path().join("a.txt")],
        true,
        &Environment::inherited(),
    )
    .unwrap();
    let said = refusal(commit(folder.path(), "Change", &Environment::inherited()));
    assert!(said.contains("user.email"), "{said}");
    assert_eq!(listed(folder.path()), ["M a.txt staged"]);
}

#[test]
fn the_hooks_of_the_repository_decide_about_a_commit() {
    let (folder, repo) = repository(&["a.txt"]);
    let root = folder.path();
    fs::write(root.join("a.txt"), "changed").unwrap();
    stage(root, &[root.join("a.txt")], true, &Environment::inherited()).unwrap();
    hook(
        &repo,
        "pre-commit",
        "echo out; echo no such spelling >&2; exit 1",
    );
    let said = refusal(commit(root, "Change", &Environment::inherited()));
    assert_eq!(said, "out\nno such spelling");
    assert_eq!(listed(root), ["M a.txt staged"], "nothing is lost");

    // One that formats the files, writes the message and leaves a program running.
    hook(
        &repo,
        "pre-commit",
        "sleep 60 & echo formatted > a.txt; git add a.txt",
    );
    hook(&repo, "commit-msg", "echo 'by the hook' >> \"$1\"");
    let started = std::time::Instant::now();
    commit(root, "Change", &Environment::inherited()).unwrap();
    assert!(started.elapsed().as_secs() < 30, "it waits for the program");
    let head = repo.head().unwrap().peel_to_commit().unwrap();
    assert_eq!(head.message(), Ok("Change\nby the hook\n"));
    assert_eq!(git_diff_new(root).unwrap().diffs, []);
    assert_eq!(
        fs::read_to_string(root.join("a.txt")).unwrap(),
        "formatted\n"
    );
}

#[test]
fn a_commit_is_signed_when_git_is_set_so() {
    let (folder, repo) = repository(&["a.txt"]);
    let root = folder.path();
    let program = repo.path().join("sign");
    let sign = |script: &str| {
        fs::write(&program, format!("#!/bin/sh\ncat > /dev/null\n{script}\n"))
            .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    };
    set(&repo, "commit.gpgsign", "true");
    set(&repo, "gpg.program", program.to_str().unwrap());
    fs::write(root.join("a.txt"), "changed").unwrap();
    stage(root, &[root.join("a.txt")], true, &Environment::inherited()).unwrap();
    sign("echo no key >&2; exit 2");
    assert!(
        refusal(commit(root, "Change", &Environment::inherited()))
            .contains("no key")
    );
    sign(
        "echo '-----BEGIN PGP SIGNATURE-----'; echo signed; \
         echo '-----END PGP SIGNATURE-----'; echo '[GNUPG:] SIG_CREATED ' >&2",
    );
    commit(root, "Change", &Environment::inherited()).unwrap();
    let head = repo.head().unwrap().target().unwrap();
    let (signature, _) = repo.extract_signature(&head, None).unwrap();
    assert!(signature.windows(6).any(|it| it == b"signed"));
}

#[test]
fn git_goes_to_the_folder_whatever_a_hook_has_set() {
    let (folder, repo) = repository(&["a.txt"]);
    let (other, _other_repo) = repository(&["a.txt"]);
    // As when the tests, or Aigent, were started by a hook of another repository.
    for (name, value) in [
        ("GIT_DIR", other.path().join(".git")),
        ("GIT_INDEX_FILE", other.path().join(".git/index")),
        ("GIT_WORK_TREE", other.path().to_path_buf()),
    ] {
        #[expect(
            unsafe_code,
            clippy::disallowed_methods,
            reason = "std has no safe way to change the environment of its process, which the code under test reads. nextest gives each test a process of its own"
        )]
        // SAFETY: nextest gives each test a process of its own.
        unsafe {
            std::env::set_var(name, value);
        };
    }
    fs::write(folder.path().join("a.txt"), "changed").unwrap();
    stage(
        folder.path(),
        &[folder.path().join("a.txt")],
        true,
        &Environment::inherited(),
    )
    .unwrap();
    commit(folder.path(), "Change", &Environment::inherited()).unwrap();
    let head = repo.head().unwrap().peel_to_commit().unwrap();
    assert_eq!(head.message(), Ok("Change\n"));
    assert_eq!(listed(other.path()), [""; 0]);
}

// Throwing away

#[test]
fn what_is_thrown_away_is_as_committed_and_its_texts_are_in_the_trash() {
    let (_home, trash) = own_trash();
    let files = ["a.txt", "sub/gone.txt", "old.txt", "staged.txt", "kept.txt"];
    let (folder, repo) = repository(&files);
    let root = folder.path();
    let write = |name: &str, text: &str| {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write("a.txt", "a changed");
    write("new/deep/new.txt", "new");
    write("kept.txt", "kept changed");
    write("staged.txt", "staged");
    let staged = [root.join("staged.txt")];
    stage(root, &staged, true, &Environment::inherited()).unwrap();
    write("staged.txt", "and changed again");
    fs::remove_dir_all(root.join("sub")).unwrap();
    rename(&repo, "old.txt", "moved.txt", true);
    let names = [
        "a.txt",
        "new/deep/new.txt",
        "staged.txt",
        "sub/gone.txt",
        "old.txt",
        "moved.txt",
    ];
    throw_away(
        root,
        &names.map(|name| root.join(name)),
        &Environment::inherited(),
    )
    .unwrap();
    assert_eq!(listed(root), ["M kept.txt"]);
    for name in ["a.txt", "sub/gone.txt", "old.txt", "staged.txt"] {
        assert_eq!(fs::read_to_string(root.join(name)).unwrap(), name);
    }
    assert!(!root.join("new").exists() && !root.join("moved.txt").exists());
    let expected = [
        ("1/a.txt", "a changed"),
        ("1/moved.txt", "old.txt"),
        ("1/new/deep/new.txt", "new"),
        ("1/staged.txt", "and changed again"),
        ("1/staged.txt.staged", "staged"),
    ];
    let expected = expected.map(|(name, text)| (name.into(), text.into()));
    assert_eq!(in_trash(&trash), expected);
}

#[test]
fn a_file_that_cannot_be_kept_is_not_thrown_away() {
    // No home folder is set, so there is no trash.
    let (folder, repo) = repository(&["a.txt"]);
    let root = folder.path();
    fs::write(root.join("a.txt"), "changed").unwrap();
    fs::write(root.join("new.txt"), "new").unwrap();
    let both = [root.join("a.txt"), root.join("new.txt")];
    throw_away(root, &both, &Environment::inherited()).unwrap_err();
    assert_eq!(listed(root), ["M a.txt", "A new.txt"]);

    // Nor when git cannot write its index, as another one is at work.
    let (_home, trash) = own_trash();
    fs::write(repo.path().join("index.lock"), "").unwrap();
    let said = refusal(throw_away(root, &both, &Environment::inherited()));
    assert!(said.contains("index.lock"), "{said}");
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "changed");
    assert_eq!(in_trash(&trash).len(), 2);
}

#[test]
fn what_is_in_the_place_of_a_deleted_file_stays() {
    let (_home, _) = own_trash();
    for (file, other, named) in
        [("a", "a/in/new.txt", "a "), ("a/b/c.txt", "a", "a is")]
    {
        let (folder, _repo) = repository(&[file]);
        let top = folder.path().join("a");
        if top.is_dir() {
            fs::remove_dir_all(&top).unwrap();
        } else {
            fs::remove_file(&top).unwrap();
        }
        let other = folder.path().join(other);
        fs::create_dir_all(other.parent().unwrap()).unwrap();
        fs::write(&other, "new").unwrap();
        let path = folder.path().join(file);
        let said = refusal(throw_away(
            folder.path(),
            std::slice::from_ref(&path),
            &Environment::inherited(),
        ));
        assert!(said.contains(named), "{said}");
        assert_eq!(fs::read_to_string(&other).unwrap(), "new");

        // Both at once leave the place free.
        throw_away(
            folder.path(),
            &[path.clone(), other],
            &Environment::inherited(),
        )
        .unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), file);
    }
}

#[test]
fn nothing_is_written_through_a_link() {
    let (_home, trash) = own_trash();
    let elsewhere = tempfile::tempdir().unwrap();
    let other = elsewhere.path().join("other.txt");
    fs::write(&other, "other").unwrap();
    let (folder, repo) = repository(&["a.txt", "b.txt"]);
    let root = folder.path();
    symlink("b.txt", root.join("link")).unwrap();
    commit_all(&repo);
    for name in ["a.txt", "link"] {
        fs::remove_file(root.join(name)).unwrap();
        symlink(&other, root.join(name)).unwrap();
        throw_away(root, &[root.join(name)], &Environment::inherited()).unwrap();
    }
    assert_eq!(fs::read_to_string(&other).unwrap(), "other");
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "a.txt");
    assert!(!root.join("a.txt").is_symlink());
    assert_eq!(
        fs::read_link(root.join("link")).unwrap(),
        Path::new("b.txt")
    );
    assert_eq!(in_trash(&trash).len(), 2);
}

#[test]
fn a_repository_in_the_repository_is_left_alone() {
    let (_home, _) = own_trash();
    let (folder, repo) = repository(&["a.txt"]);
    let root = folder.path();
    let sub = git2::Repository::init(root.join("sub")).unwrap();
    commit_empty(&sub);
    add(&repo, "sub");
    commit_all(&repo);
    commit_empty(&sub);
    git2::Repository::init(root.join("own")).unwrap();
    fs::write(root.join("own/file"), "own").unwrap();
    for name in ["sub", "own"] {
        let said = refusal(throw_away(
            root,
            &[root.join(name)],
            &Environment::inherited(),
        ));
        assert!(said.contains("a repository of its own"), "{said}");
    }
    assert_eq!(fs::read_to_string(root.join("own/file")).unwrap(), "own");
}
