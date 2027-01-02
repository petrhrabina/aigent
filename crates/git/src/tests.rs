//! What git says of a repository, the patches, and what changes it.

use std::{
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
};

use buffer::OpenFiles;
use floem_rope::Rope;
use process::Environment;

use crate::patch::{line_changes, patch, path_from};
use crate::read::state;
use crate::support::{commit_all, in_trash, own_trash, repository};
use crate::write::{commit, stage, throw_away};
use crate::{ChangeKind, Error, LineChange, LineCounts, Operation, Patch, Staged};

/// A repository with `a.txt` and `sub/a.txt`, opened in one of the ways that a user can open it.
pub(crate) struct Opened {
    pub what: &'static str,
    /// What is opened.
    pub folder: PathBuf,
    /// The top folder of the repository as it is named from there.
    pub root: PathBuf,
    _held: [tempfile::TempDir; 2],
}

impl Opened {
    /// The full path that is told of the file with this name in git.
    pub fn told(&self, name: &str) -> PathBuf {
        match name.strip_prefix("sub/") {
            Some(rest) if self.folder != self.root => self.folder.join(rest),
            _ => self.root.join(name),
        }
    }
}

pub(crate) fn opened() -> impl Iterator<Item = Opened> {
    // Each gives what is opened and the top folder, from a repository and an empty folder beside it.
    type Open = fn(&git2::Repository, &Path, &Path) -> (PathBuf, PathBuf);
    let ways: [(&'static str, Open); 6] = [
        ("the top folder", |_, top, _| (top.into(), top.into())),
        ("a folder in it", |_, top, _| (top.join("sub"), top.into())),
        ("a folder in a worktree", |repo, _, beside| {
            let tree = beside.join("tree");
            repo.worktree("tree", &tree, None).unwrap();
            (tree.join("sub"), tree)
        }),
        ("a folder whose git is elsewhere", |repo, top, beside| {
            // A submodule is made so.
            let git = beside.join("git");
            fs::rename(repo.path(), &git).unwrap();
            let named = format!("gitdir: {}", git.display());
            fs::write(top.join(".git"), named).unwrap();
            (top.join("sub"), top.into())
        }),
        ("a folder behind a link to the top one", |_, top, beside| {
            let link = beside.join("link");
            fs::symlink(top, &link).unwrap();
            (link.join("sub"), link)
        }),
        ("a link to a folder in it", |_, top, beside| {
            let link = beside.join("sub");
            fs::symlink(top.join("sub"), &link).unwrap();
            (link, top.canonicalize().unwrap())
        }),
    ];
    ways.into_iter().map(|(what, open)| {
        let (held, repo) = repository(&["a.txt", "sub/a.txt"]);
        let beside = tempfile::tempdir().unwrap();
        let (folder, root) = open(&repo, held.path(), beside.path());
        Opened {
            what,
            folder,
            root,
            _held: [held, beside],
        }
    })
}

/// Twenty lines that no other `name` has.
fn lines_of(name: impl std::fmt::Display) -> String {
    let lines: Vec<_> = (0..20)
        .map(|line| format!("{name}, line {line}\n"))
        .collect();
    lines.concat()
}

/// Takes these files into the index as they are in the folder, or as they are not there.
fn stage_all<T: AsRef<Path>>(repo: &git2::Repository, names: &[T]) {
    let top = repo.workdir().unwrap();
    let mut index = repo.index().unwrap();
    index.read(true).unwrap();
    // First those that are gone: on a disk that ignores case one can have the name of another.
    let in_folder = |name: &Path| {
        let mut files = fs::read_dir(top.join(name).parent().unwrap()).unwrap();
        files.any(|it| Some(it.unwrap().file_name().as_ref()) == name.file_name())
    };
    let (there, gone): (Vec<&Path>, Vec<&Path>) = names
        .iter()
        .map(AsRef::as_ref)
        .partition(|name| in_folder(name));
    for name in gone {
        index.remove_path(name).unwrap();
    }
    for name in there {
        index.add_path(name).unwrap();
    }
    index.write().unwrap();
}

/// Renames the file and stages it.
fn rename(repo: &git2::Repository, old: &str, new: &str) {
    let top = repo.workdir().unwrap();
    fs::rename(top.join(old), top.join(new)).unwrap();
    stage_all(repo, &[old, new]);
}

/// Of each changed file its kind, its name in the folder and where it was before it was renamed.
fn kinds(folder: &Path) -> Vec<(ChangeKind, String, Option<String>)> {
    let name = |path: &PathBuf| {
        let name = path.strip_prefix(folder).unwrap();
        name.to_str().unwrap().to_string()
    };
    let files = state(folder).unwrap().files;
    let files = files.iter();
    files
        .map(|it| (it.kind, name(&it.path), it.old_path.as_ref().map(name)))
        .collect()
}

fn renamed(old: &str, new: &str) -> (ChangeKind, String, Option<String>) {
    (ChangeKind::Renamed, new.into(), Some(old.into()))
}

#[test]
fn a_change_has_the_path_by_which_its_folder_was_opened() {
    for it in opened() {
        for name in ["a.txt", "new.txt", "sub/new.txt"] {
            fs::write(it.root.join(name), "another").unwrap();
        }
        fs::remove_file(it.root.join("sub/a.txt")).unwrap();
        let mut expected = [
            (it.told("a.txt"), ChangeKind::Modified),
            (it.told("new.txt"), ChangeKind::Added),
            (it.told("sub/a.txt"), ChangeKind::Deleted),
            (it.told("sub/new.txt"), ChangeKind::Added),
        ];
        expected.sort_by(|one, other| one.0.cmp(&other.0));
        let files = state(&it.folder).unwrap().files.into_iter();
        let files: Vec<_> = files.map(|file| (file.path, file.kind)).collect();
        assert_eq!(files, expected, "{}", it.what);
    }
}

#[test]
fn lines_are_counted_against_the_last_commit_whatever_is_staged() {
    let (folder, repo) = repository(&["edited", "gone", "moved"]);
    let top = folder.path();
    fs::write(top.join("edited"), "edited\nmore\n").unwrap();
    fs::write(top.join("new"), "1\n2\n3\n").unwrap();
    fs::remove_file(top.join("gone")).unwrap();
    fs::rename(top.join("moved"), top.join("there")).unwrap();
    let counts = || {
        let files = state(top).unwrap().files.into_iter();
        let lines = files.filter_map(|it| it.lines);
        lines.fold((0, 0), |(added, removed), it| {
            (added + it.added, removed + it.removed)
        })
    };
    // The text of "edited" had no break at its end, so its first line is another one too.
    assert_eq!(counts(), (5, 2), "nothing is staged");
    stage_all(&repo, &["new", "gone"]);
    assert_eq!(counts(), (5, 2), "a part is staged");
    stage_all(&repo, &["edited", "moved", "there"]);
    assert_eq!(counts(), (5, 2), "all is staged");
}

#[test]
fn a_file_that_was_staged_and_is_gone_is_no_rename() {
    let (folder, repo) = repository(&["kept"]);
    fs::write(folder.path().join("new"), "new").unwrap();
    stage_all(&repo, &["new"]);
    fs::remove_file(folder.path().join("new")).unwrap();
    assert_eq!(
        kinds(folder.path()),
        [(ChangeKind::Added, "new".into(), None)]
    );
}

#[test]
fn a_rename_with_an_edit_is_one_change() {
    let text = lines_of("text");
    let edited = text.clone() + "one more\n";
    for (what, in_index, in_folder) in [
        ("only renamed", &text, &text),
        ("edited since", &text, &edited),
        ("staged with the edit", &edited, &edited),
        ("the edit taken back since", &edited, &text),
    ] {
        let (folder, repo) = repository(&["kept"]);
        let top = folder.path();
        fs::write(top.join("old"), &text).unwrap();
        commit_all(&repo);
        fs::write(top.join("old"), in_index).unwrap();
        rename(&repo, "old", "new");
        fs::write(top.join("new"), in_folder).unwrap();
        assert_eq!(kinds(top), [renamed("old", "new")], "{what}");
        let added = usize::from(in_folder == &edited);
        let lines = state(top).unwrap().files[0].lines;
        assert_eq!(lines.map(|it| (it.added, it.removed)), Some((added, 0)));
    }
}

/// `git status` shows two changes in these cases too.
#[test]
fn a_rename_is_one_only_when_all_of_it_is_staged() {
    let (added, deleted) = (ChangeKind::Added, ChangeKind::Deleted);
    for staged in [&[][..], &["old"], &["new"]] {
        let (folder, repo) = repository(&["old"]);
        let top = folder.path();
        fs::rename(top.join("old"), top.join("new")).unwrap();
        stage_all(&repo, staged);
        assert_eq!(
            kinds(top),
            [(added, "new".into(), None), (deleted, "old".into(), None)],
            "{staged:?}"
        );
    }
}

/// A repository where `count` files were moved from the folder `old` to `new` and staged, and those that
/// `is_edited` picks were edited.
fn with_moved_folder(
    count: usize,
    is_edited: impl Fn(usize) -> bool,
) -> (tempfile::TempDir, git2::Repository) {
    let (folder, repo) = repository(&["kept"]);
    let (old, new) = (folder.path().join("old"), folder.path().join("new"));
    fs::create_dir(&old).unwrap();
    for number in 0..count {
        fs::write(old.join(number.to_string()), lines_of(number)).unwrap();
    }
    commit_all(&repo);
    fs::rename(&old, &new).unwrap();
    for number in (0..count).filter(|number| is_edited(*number)) {
        let text = lines_of(number) + "one more\n";
        fs::write(new.join(number.to_string()), text).unwrap();
    }
    assert!(git(folder.path(), &["add", "--all"]));
    (folder, repo)
}

/// libgit2 by itself looks at a thousand deleted files for each new one.
#[test]
fn a_large_folder_is_moved_file_by_file() {
    let (folder, _repo) = with_moved_folder(1_200, |number| number == 7);
    let mut expected: Vec<_> = (0..1_200)
        .map(|number| renamed(&format!("old/{number}"), &format!("new/{number}")))
        .collect();
    expected.sort_by(|one, other| one.1.cmp(&other.1));
    assert_eq!(kinds(folder.path()), expected);
}

/// It would take long, and it is done after every save.
#[test]
fn many_files_that_were_moved_and_edited_are_not_compared() {
    let (folder, _repo) = with_moved_folder(201, |_| true);
    let kinds = kinds(folder.path());
    assert_eq!(kinds.len(), 2 * 201);
    assert!(kinds.iter().all(|(_, _, old)| old.is_none()));
}

#[test]
fn a_renamed_file_and_its_copy_are_a_rename_and_a_new_file() {
    let (folder, repo) = repository(&["old"]);
    let top = folder.path();
    fs::copy(top.join("old"), top.join("copy")).unwrap();
    rename(&repo, "old", "new");
    stage_all(&repo, &["copy"]);
    assert_eq!(
        kinds(top),
        [
            renamed("old", "copy"),
            (ChangeKind::Added, "new".into(), None)
        ]
    );
}

#[test]
fn another_text_under_another_name_is_no_rename() {
    let (folder, repo) = repository(&["old"]);
    let top = folder.path();
    fs::write(top.join("old"), lines_of("another")).unwrap();
    rename(&repo, "old", "new");
    assert_eq!(
        kinds(top),
        [
            (ChangeKind::Added, "new".into(), None),
            (ChangeKind::Deleted, "old".into(), None),
        ]
    );
}

/// As in a clone without the texts of old files.
#[test]
fn the_changes_are_told_where_git_has_lost_an_old_text() {
    let (folder, repo) = repository(&["edited", "old"]);
    let top = folder.path();
    let lost = repo.head().unwrap().peel_to_tree().unwrap();
    let lost = lost.get_name("old").unwrap().id().to_string();
    fs::write(top.join("edited"), "another").unwrap();
    fs::write(top.join("old"), "old and more").unwrap();
    rename(&repo, "old", "new");
    stage_all(&repo, &["edited"]);
    let (start, rest) = lost.split_at(2);
    fs::remove_file(repo.path().join("objects").join(start).join(rest)).unwrap();
    assert_eq!(
        kinds(top),
        [
            (ChangeKind::Modified, "edited".into(), None),
            (ChangeKind::Added, "new".into(), None),
            (ChangeKind::Deleted, "old".into(), None),
        ]
    );
}

/// The changed files by their names in the folder, with the first letter of the change and how much of
/// it is staged.
fn listed(folder: &Path) -> Vec<String> {
    let files = state(folder).unwrap().files.into_iter();
    files
        .map(|file| {
            let kind = &format!("{:?}", file.kind)[..1];
            let staged = match file.staged {
                Staged::No => "",
                Staged::Partly => " partly",
                Staged::Yes => " staged",
            };
            let name = file.path.strip_prefix(folder).unwrap().display();
            format!("{kind} {name}{staged}")
        })
        .collect()
}

/// The names of all files in the last commit.
fn committed(repo: &git2::Repository) -> Vec<String> {
    let mut all = git2::Index::new().unwrap();
    let tree = repo.head().unwrap().peel_to_tree().unwrap();
    all.read_tree(&tree).unwrap();
    all.iter()
        .map(|entry| String::from_utf8(entry.path).unwrap())
        .collect()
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

/// All that git or the rules have said against it.
#[track_caller]
fn refusal(result: anyhow::Result<()>) -> String {
    let result = result.map_err(|error| Error::of("It was not done", &error));
    crate::support::refusal(result)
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
    fs::symlink("a.txt", root.join("e.txt")).unwrap();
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
    let known = state(root).unwrap();
    let lines = |name: &str| {
        let file = known.files.iter().find(|it| it.path == root.join(name));
        file.unwrap().lines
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
    rename(&repo, "old.txt", "new.txt");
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
    rename(&repo, "old.txt", "new.txt");
    let known = state(root).unwrap();
    assert_eq!(listed(root), ["R new.txt staged"]);
    let lines = LineCounts {
        added: 1,
        removed: 0,
    };
    assert_eq!(known.files[0].lines, Some(lines));
}

/// Whether the program git has done it.
fn git(folder: &Path, arguments: &[&str]) -> bool {
    let mut git = Environment::inherited().command("git");
    let output = git.current_dir(folder).args(arguments).output();
    output.unwrap().status.success()
}

/// A repository that waits for the end of a merge: both branches have another `a.txt`, and only the merged one
/// another `b.txt`.
fn in_a_merge() -> (tempfile::TempDir, git2::Repository) {
    let (folder, repo) = repository(&["a.txt", "b.txt"]);
    let top = folder.path();
    assert!(git(top, &["switch", "-c", "other"]));
    fs::write(top.join("a.txt"), "of the other\n").unwrap();
    fs::write(top.join("b.txt"), "of the other\n").unwrap();
    commit_all(&repo);
    assert!(git(top, &["switch", "-"]));
    fs::write(top.join("a.txt"), "of this one\n").unwrap();
    commit_all(&repo);
    assert!(!git(top, &["merge", "other"]), "it has a conflict");
    (folder, repo)
}

#[test]
fn a_merge_is_told_and_ends_with_a_commit_of_the_solved_conflict() {
    let (folder, repo) = in_a_merge();
    let root = folder.path();
    let known = state(root).unwrap();
    assert_eq!(known.operation, Some(Operation::Merge));
    assert_eq!(listed(root), ["C a.txt", "M b.txt staged"]);
    let of_a = patch(
        root,
        &known.files,
        Some(&root.join("a.txt")),
        &OpenFiles::default(),
    );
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
    let known = state(root).unwrap();
    assert_eq!((known.operation, known.files.len()), (None, 0));
}

// The patch

fn patch_of(folder: &Path, file: &str) -> Patch {
    let known = state(folder).unwrap().files;
    patch(
        folder,
        &known,
        Some(&folder.join(file)),
        &OpenFiles::default(),
    )
    .unwrap()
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
    assert_eq!(modified.files[0].path, "a.txt");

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
    let known = state(root).unwrap().files;
    let all = patch(root, &known, None, &OpenFiles::default()).unwrap();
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
    let open = OpenFiles::default();
    let _a = open.open(&a, Rope::from("written\n"));
    let known = state(root).unwrap().files;
    let text = patch(root, &known, Some(&a), &open).unwrap().text;
    assert!(
        text.contains("+written\n") && !text.contains("saved"),
        "{text}"
    );

    // Of a file that nobody has saved a change of, git says nothing yet.
    let b = root.join("b.txt");
    let _b = open.open(&b, Rope::from("written\n"));
    let text = patch(root, &known, Some(&b), &open).unwrap().text;
    assert!(text.contains("+written\n"));
    let text = patch(root, &known, Some(&b), &OpenFiles::default())
        .unwrap()
        .text;
    assert_eq!(text, "", "it is as it was committed");
}

#[test]
fn a_patch_of_what_is_no_plain_text_says_what_it_is() {
    let (folder, repo) = repository(&["a.png", "file", "big.txt"]);
    let root = folder.path();
    let sub = git2::Repository::init(root.join("sub")).unwrap();
    commit_empty(&sub);
    fs::symlink("one", root.join("link")).unwrap();
    add(&repo, "sub");
    commit_all(&repo);
    fs::write(root.join("a.png"), [0, 1, 2, 3]).unwrap();
    assert!(patch_of(root, "a.png").text.contains("Binary files"));

    fs::remove_file(root.join("link")).unwrap();
    fs::symlink("two", root.join("link")).unwrap();
    let text = patch_of(root, "link").text;
    assert!(text.contains("-one\n") && text.contains("+two\n"), "{text}");
    // A link in the place of a file: git calls it a file deleted and another one added.
    fs::remove_file(root.join("file")).unwrap();
    fs::symlink("one", root.join("file")).unwrap();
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
            line_changes(root, &[], &a, Some(&Rope::from("1\r\n2\r\n3\r\n")))
                .unwrap();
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

    for it in opened() {
        let (what, folder, root) = (it.what, &it.folder, &it.root);
        fs::write(root.join("a.txt"), "changed\n").unwrap();
        fs::write(root.join("sub/a.txt"), "changed\n").unwrap();
        let known = state(folder).unwrap().files;
        let all = patch(folder, &known, None, &OpenFiles::default()).unwrap();
        let files = all
            .files
            .iter()
            .map(|it| (it.name.as_str(), it.path.clone()));
        let expected = ["a.txt", "sub/a.txt"];
        let from = |name| path_from(folder, &it.told(name)).unwrap();
        let expected = expected.map(|name| (name, from(name)));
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
        let changes =
            line_changes(root, &[], path, Some(&Rope::from(text))).unwrap();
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
    let none = line_changes(elsewhere.path(), &[], &a, Some(&Rope::from("b")));
    assert_eq!(none.unwrap(), None, "no repository");
}

// Staging and the commit

#[test]
fn a_commit_takes_what_is_staged_and_leaves_the_rest() {
    for it in opened() {
        let (what, folder, root) = (it.what, &it.folder, &it.root);
        let repo = git2::Repository::open(root).unwrap();
        fs::write(root.join("a.txt"), "staged").unwrap();
        fs::write(root.join("new.txt"), "new").unwrap();
        fs::write(root.join("sub/new.txt"), "new").unwrap();
        fs::remove_file(root.join("sub/a.txt")).unwrap();
        let paths = ["a.txt", "sub/a.txt", "sub/new.txt"];
        let paths = paths.map(|name| it.told(name));
        stage(folder, &paths, true, &Environment::inherited()).unwrap();
        // It was written again since, that is not for this commit.
        fs::write(root.join("a.txt"), "later").unwrap();
        commit(
            folder,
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
        let left = state(folder).unwrap().files.into_iter();
        assert_eq!(
            left.map(|file| (file.path, file.kind)).collect::<Vec<_>>(),
            [
                (it.told("a.txt"), ChangeKind::Modified),
                (it.told("new.txt"), ChangeKind::Added),
            ],
            "{what}"
        );
        assert!(
            refusal(commit(folder, "Nothing", &Environment::inherited()))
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
        rename(&repo, "Old.txt", "old.txt");
        (folder, repo)
    };
    let (folder, repo) = renamed();
    commit(folder.path(), "Case", &Environment::inherited()).unwrap();
    assert_eq!(committed(&repo), ["kept.txt", "old.txt"]);
    assert_eq!(state(folder.path()).unwrap().files, []);

    let (folder, _repo) = renamed();
    let root = folder.path();
    throw_away(
        root,
        &[root.join("Old.txt"), root.join("old.txt")],
        &Environment::inherited(),
    )
    .unwrap();
    assert_eq!(state(root).unwrap().files, []);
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
    assert_eq!(state(root).unwrap().files, []);

    repo.set_head_detached(first).unwrap();
    let known = state(root).unwrap();
    assert!(known.is_detached);
    assert_eq!(known.branch.as_deref(), Some(&first.to_string()[..7]));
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
    assert_eq!(state(root).unwrap().files, []);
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
    rename(&repo, "old.txt", "moved.txt");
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
fn a_deleted_file_does_not_come_back_over_another_one() {
    let (_home, _) = own_trash();
    // The committed file, what was made where it or its folder was, and what the refusal says.
    for (committed, in_its_place, reason) in [
        ("a", "a/b/new", "a folder with files"),
        ("a/b/c", "a", "a is in the way"),
        ("a/b/c", "a/b", "a/b is in the way"),
    ] {
        let (folder, _repo) = repository(&[committed]);
        let top = folder.path();
        let (committed, other) = (top.join(committed), top.join(in_its_place));
        fs::remove_file(&committed).unwrap();
        if other.is_dir() {
            fs::remove_dir_all(&other).unwrap();
        }
        fs::create_dir_all(other.parent().unwrap()).unwrap();
        fs::write(&other, "mine").unwrap();
        let restore = |paths: &[&PathBuf]| {
            let paths: Vec<_> = paths.iter().copied().cloned().collect();
            throw_away(top, &paths, &Environment::inherited())
        };
        let said = refusal(restore(&[&committed]));
        assert!(said.contains(reason), "{said}");
        assert_eq!(fs::read_to_string(&other).unwrap(), "mine");
        // The user has given up the other one too.
        restore(&[&committed, &other]).unwrap();
        assert!(committed.is_file() && state(top).unwrap().files.is_empty());
    }
}

#[test]
fn the_target_of_a_link_keeps_its_text() {
    let (_home, trash) = own_trash();
    let (folder, repo) = repository(&["file", "aim"]);
    let top = folder.path();
    let link = top.join("link");
    fs::symlink("aim", &link).unwrap();
    commit_all(&repo);

    // Both lead out of the repository now.
    let target = tempfile::NamedTempFile::new().unwrap();
    fs::write(target.path(), "not of git").unwrap();
    let both = [top.join("file"), link.clone()];
    for path in &both {
        fs::remove_file(path).unwrap();
        fs::symlink(target.path(), path).unwrap();
    }
    throw_away(top, &both, &Environment::inherited()).unwrap();

    assert_eq!(fs::read_to_string(target.path()).unwrap(), "not of git");
    assert!(both[0].symlink_metadata().unwrap().is_file());
    assert_eq!(fs::read_to_string(&both[0]).unwrap(), "file");
    assert_eq!(fs::read_link(&link).unwrap(), Path::new("aim"));
    let kept = in_trash(&trash);
    assert_eq!(kept.len(), 2, "the links themselves: {kept:?}");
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
