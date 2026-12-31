//! What the copies of open files do over real folders, without a window.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use buffer::OpenFiles;
use document::{
    Copies, DocumentCopy, DocumentEdit, FileId, LocalCopies, News, OnDisk, Saved,
};
use fs::Watches;
use futures::channel::mpsc::UnboundedReceiver;
use git::{LineChange, LocalRepositories};
use lsp::ServedFolders;
use plugin::LocalPlugins;
use process::Environment;

/// Far more than anything here takes.
const LONG: Duration = Duration::from_secs(20);

/// The folders with the language servers that the installed plugins give.
fn folders() -> ServedFolders {
    let plugins = Arc::new(LocalPlugins::default());
    ServedFolders::new(lsp::IDLE, Environment::inherited(), plugins)
}

struct Test {
    folder: tempfile::TempDir,
    cwd: PathBuf,
    open_files: OpenFiles,
    copies: LocalCopies,
}

impl Test {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        paths::Directory::set_home(&folder.path().join("home")).unwrap();
        let cwd = folder.path().join("app");
        fs::create_dir_all(&cwd).unwrap();
        let open_files = OpenFiles::default();
        let copies =
            LocalCopies::new(folders(), Watches::new().unwrap(), open_files.clone());
        Self {
            folder,
            cwd,
            open_files,
            copies,
        }
    }

    fn open(&self, path: &str) -> Box<dyn DocumentCopy> {
        self.copies.open(&self.cwd, path).unwrap().copy
    }

    /// What is told once somebody else has changed the file.
    fn changed(&self, path: &str) -> News {
        News::FileChanged(FileId {
            cwd: self.cwd.clone(),
            path: path.to_string(),
        })
    }

    fn write(&self, path: &str, text: &str) -> PathBuf {
        let path = self.cwd.join(path);
        fs::write(&path, text).unwrap();
        path
    }

    /// What those who read files see, `None` when it is not open.
    fn seen(&self, path: &Path) -> Option<String> {
        self.open_files.text(path).map(|it| it.to_string())
    }
}

/// `text` at the start of one that has `length` bytes.
fn insert(text: &str, length: usize) -> Vec<DocumentEdit> {
    vec![DocumentEdit {
        range: 0..0,
        text: text.to_string(),
        length_before: length,
    }]
}

fn wait_until(what: &str, mut is_so: impl FnMut() -> bool) {
    let started = Instant::now();
    while !is_so() {
        assert!(started.elapsed() < LONG, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for(news: &mut UnboundedReceiver<News>, what: &News) {
    wait_until(&format!("{what:?}"), || {
        news.try_recv().is_ok_and(|it| it == *what)
    });
}

/// Without the texts, which are too long to be shown.
fn assert_whole(text: &str, expected: &str) {
    let is_same = text == expected;
    assert!(is_same, "{} bytes of {}", text.len(), expected.len());
}

#[test]
fn a_file_that_cannot_be_shown_says_why() {
    let test = Test::new();
    fs::create_dir(test.cwd.join("src")).unwrap();
    test.write("src/a.rs", "src/a.rs");
    let binary = test.cwd.join("a.bin");
    fs::write(&binary, [0xff, 0x00]).unwrap();
    // It takes no room on the disk.
    let big = fs::File::create(test.cwd.join("big.txt")).unwrap();
    big.set_len(100 * 1024 * 1024 + 1).unwrap();

    let content = |path: &str| {
        let opened = test.copies.open(&test.cwd, path);
        opened.map(|opened| opened.text)
    };
    assert_eq!(content("src/a.rs").unwrap(), "src/a.rs");
    for (path, message) in [
        ("a.bin", "a.bin is not a text file"),
        (
            "big.txt",
            "big.txt is too big to open, it has 101 MB and the limit is 100 MB",
        ),
        ("src", "src is not a file"),
        ("b.rs", "The file b.rs does not exist"),
    ] {
        assert_eq!(content(path).unwrap_err().to_string(), message);
    }
    assert_eq!(test.seen(&binary), None);
}

#[test]
fn an_edit_that_does_not_follow_asks_once_for_the_whole_text() {
    let test = Test::new();
    test.write("a.txt", "alpha");
    let mut news = test.copies.news();
    let mut asked = || {
        let told = std::iter::from_fn(|| news.try_recv().ok());
        told.filter(|it| matches!(it, News::OutOfStep(_))).count()
    };
    let now = || {
        let copy = test.copies.text(&test.cwd, "a.txt").unwrap();
        (copy.revision, copy.text)
    };
    let copy = test.open("a.txt");
    copy.change(insert("1", 5), 2).unwrap();
    assert_eq!(now(), (2, "1alpha".to_string()));
    // The third is lost.
    copy.change(insert("3", 7), 4).unwrap();
    copy.change(insert("4", 8), 5).unwrap();
    assert_eq!(now(), (2, "1alpha".to_string()));
    assert_eq!(asked(), 1);
    // A save of a text that is not here writes nothing.
    let refused = copy.save(5).unwrap()();
    assert_eq!(refused, Err(document::CopyError::OutOfStep));
    copy.replace("4321alpha".to_string(), 6).unwrap();
    copy.change(insert("5", 9), 7).unwrap();
    assert_eq!(now(), (7, "54321alpha".to_string()));
    assert_eq!(asked(), 0);

    // Another opening of the same file is on its own.
    let second = test.open("a.txt");
    drop(copy);
    assert_eq!(now(), (1, "alpha".to_string()));
    drop(second);
    assert!(test.copies.text(&test.cwd, "a.txt").is_err());
}

#[test]
fn the_text_of_an_open_file_is_there_for_all_until_it_is_closed() {
    let test = Test::new();
    let path = test.write("a.txt", "alpha");
    let copy = test.open("a.txt");
    assert_eq!(test.seen(&path).as_deref(), Some("alpha"));
    copy.change(insert("1", 5), 2).unwrap();
    assert_eq!(test.seen(&path).as_deref(), Some("1alpha"));
    copy.replace("beta".to_string(), 3).unwrap();
    assert_eq!(test.seen(&path).as_deref(), Some("beta"));
    drop(copy);
    wait_until("the end of the file", || test.seen(&path).is_none());
}

#[test]
fn a_save_that_takes_long_holds_no_other_file_up() {
    let test = Test::new();
    let slow = test.write("slow.txt", "slow");
    let other = test.write("other.txt", "other");
    let (copy, second) = (test.open("slow.txt"), test.open("other.txt"));
    // Whoever reads a pipe waits until somebody writes to it, as on a disk that hangs.
    fs::remove_file(&slow).unwrap();
    let made = Environment::inherited()
        .command("mkfifo")
        .arg(&slow)
        .status();
    assert!(made.unwrap().success());
    copy.change(insert("1", 4), 2).unwrap();
    let (ended, end) = std::sync::mpsc::channel();
    let answer = copy.save(2).unwrap();
    std::thread::spawn(move || ended.send(answer()));

    // Its own edits are seen at once too.
    copy.change(insert("2", 5), 3).unwrap();
    assert_eq!(test.seen(&slow).as_deref(), Some("21slow"));
    second.change(insert("1", 5), 2).unwrap();
    let saved = second.save(2).unwrap()();
    assert!(matches!(saved, Ok(Saved::Written(_))), "{saved:?}");
    assert_eq!(fs::read_to_string(&other).unwrap(), "1other");
    // A file can be opened meanwhile.
    test.write("third.txt", "third");
    drop(test.open("third.txt"));
    assert!(end.try_recv().is_err(), "the slow one still waits");

    fs::File::options().write(true).open(&slow).unwrap();
    let saved = end.recv_timeout(LONG).unwrap();
    assert_eq!(saved, Ok(Saved::Refused), "it is another file now");
}

/// The tab is closed and the file is opened at once again.
#[test]
fn a_file_that_is_opened_again_waits_for_its_last_save() {
    let test = Test::new();
    let path = test.write("a.txt", "");
    for round in 1..4 {
        let written = format!("{round}\n").repeat(500_000);
        let copy = test.open("a.txt");
        copy.replace(written.clone(), 7).unwrap();
        let saved = copy.save(7).unwrap();
        drop(copy);
        let opened = test.copies.open(&test.cwd, "a.txt").unwrap();
        assert_whole(&opened.text, &written);
        assert!(matches!(saved(), Ok(Saved::Written(_))));
        assert_whole(&fs::read_to_string(&path).unwrap(), &written);
    }
}

/// As a file of the repository by the main folder and by a worktree of it that has a link to it.
#[test]
fn of_two_saves_of_one_file_from_two_folders_one_is_refused() {
    let test = Test::new();
    let path = test.cwd.join("a.txt");
    let other = test.folder.path().join("other");
    fs::create_dir(&other).unwrap();
    fs::symlink(&path, other.join("a.txt")).unwrap();
    let texts = ["one\n", "two\n"].map(|it| it.repeat(100_000));
    for _ in 0..20 {
        fs::write(&path, "alpha").unwrap();
        let copies = [&test.cwd, &other]
            .map(|cwd| test.copies.open(cwd, "a.txt").unwrap().copy);
        for (copy, new) in copies.iter().zip(&texts) {
            copy.replace(new.clone(), 2).unwrap();
            // Both are ready, so that the saves begin at once.
            copy.read_disk().unwrap()().unwrap();
        }
        let saves = copies.each_ref().map(|copy| copy.save(2).unwrap());
        let ends = saves.map(|answer| answer().unwrap());
        let written = ends.iter().position(|it| matches!(it, Saved::Written(_)));
        assert!(ends.contains(&Saved::Refused), "{ends:?}");
        let written = &texts[written.unwrap()];
        assert_whole(&fs::read_to_string(&path).unwrap(), written);
    }
}

#[test]
fn a_file_that_goes_and_comes_back_is_told() {
    let test = Test::new();
    let mut news = test.copies.news();
    let outside = test.folder.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let outside = outside.join("b.txt");
    fs::write(&outside, "beta").unwrap();
    let inside = test.write("a.txt", "alpha");
    for (path, file) in [("a.txt", &inside), (outside.to_str().unwrap(), &outside)] {
        let copy = test.open(path);
        let changed = test.changed(path);
        let on_disk = || copy.read_disk().unwrap()().unwrap();
        fs::remove_file(file).unwrap();
        wait_for(&mut news, &changed);
        assert_eq!(on_disk(), OnDisk::NoFile);
        fs::write(file, "back").unwrap();
        wait_for(&mut news, &changed);
        assert!(matches!(on_disk(), OnDisk::Text { text, .. } if text == "back"));
        // It is watched again.
        fs::write(file, "and changed").unwrap();
        wait_for(&mut news, &changed);

        // The own save of one that is gone is no news, and what comes after it is.
        fs::remove_file(file).unwrap();
        wait_for(&mut news, &changed);
        copy.replace("mine".to_string(), 2).unwrap();
        assert!(matches!(copy.save(2).unwrap()(), Ok(Saved::Written(_))));
        std::thread::sleep(Duration::from_millis(700));
        assert!(news.try_recv().is_err(), "it was our own save");
        fs::write(file, "theirs").unwrap();
        wait_for(&mut news, &changed);
    }
}

/// As a dependency that is linked from another place, and then from yet another.
#[test]
fn a_link_that_leads_to_another_file_is_followed_there() {
    let test = Test::new();
    let mut news = test.copies.news();
    let [targets, links] = ["targets", "links"].map(|name| {
        let folder = test.folder.path().join(name);
        fs::create_dir(&folder).unwrap();
        folder
    });
    for link in [test.cwd.join("a.txt"), links.join("a.txt")] {
        let [one, two] = ["one.txt", "two.txt"].map(|name| {
            let target = targets.join(name);
            fs::write(&target, name).unwrap();
            target
        });
        fs::symlink(&one, &link).unwrap();
        let path = link.to_str().unwrap();
        let _copy = test.open(path);
        let changed = test.changed(path);
        fs::remove_file(&one).unwrap();
        wait_for(&mut news, &changed);
        fs::remove_file(&link).unwrap();
        fs::symlink(&two, &link).unwrap();
        wait_for(&mut news, &changed);
        fs::write(&two, "theirs").unwrap();
        wait_for(&mut news, &changed);
    }
}

/// The folder of the workspace is told nothing of what is behind a link.
#[test]
fn a_file_in_a_linked_folder_that_comes_back_is_told() {
    let test = Test::new();
    let mut news = test.copies.news();
    let real = test.folder.path().join("real");
    fs::create_dir(&real).unwrap();
    fs::symlink(&real, test.cwd.join("linked")).unwrap();
    let file = test.write("linked/a.txt", "alpha");
    let _copy = test.open("linked/a.txt");
    let changed = test.changed("linked/a.txt");
    fs::remove_file(&file).unwrap();
    wait_for(&mut news, &changed);
    fs::write(&file, "back").unwrap();
    wait_for(&mut news, &changed);
}

#[test]
fn each_open_file_has_its_text_and_its_changed_lines() {
    let mut test = Test::new();
    let git = |args: &[&str]| {
        let mut git = Environment::inherited().command("git");
        let who = ["-c", "user.name=a", "-c", "user.email=a@b.c"];
        let status = git.current_dir(&test.cwd).args(who).args(args).status();
        assert!(status.unwrap().success(), "{args:?}");
    };
    test.write("a.txt", "one\ntwo\n");
    test.write("b.txt", "beta\n");
    git(&["init", "--quiet"]);
    git(&["add", "."]);
    git(&["commit", "--quiet", "--no-gpg-sign", "--message", "both"]);
    let copy = test.open("a.txt");
    assert_eq!(
        copy.changes().unwrap()(),
        Ok(None),
        "it has no repositories"
    );
    drop(copy);

    let repositories = LocalRepositories::new(
        Watches::new().unwrap(),
        test.open_files.clone(),
        Environment::inherited(),
    );
    test.copies = test.copies.with_repositories(Arc::new(repositories));
    let copies = ["a.txt", "b.txt"].map(|path| test.open(path));
    copies[0].change(insert("zero\n", 8), 2).unwrap();
    let texts = ["a.txt", "b.txt"]
        .map(|path| test.copies.text(&test.cwd, path).unwrap().text);
    assert_eq!(texts, ["zero\none\ntwo\n", "beta\n"]);
    let changes = copies.each_ref().map(|copy| copy.changes().unwrap()());
    let added = LineChange {
        start: 0,
        count: 1,
        removed: 0,
    };
    assert_eq!(changes, [Ok(Some(vec![added])), Ok(Some(Vec::new()))]);
}
