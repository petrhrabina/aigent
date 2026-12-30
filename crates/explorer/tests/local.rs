//! The files of a folder on the disk.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use explorer::{Error, Files, LocalFiles};
use fs::Watches;

/// Far more than it takes on a busy computer.
const LIMIT: Duration = Duration::from_secs(20);

struct Test {
    folder: tempfile::TempDir,
    files: LocalFiles,
}

fn start() -> Test {
    Test {
        folder: tempfile::tempdir().unwrap(),
        files: LocalFiles::new(Watches::new().unwrap()),
    }
}

impl Test {
    /// Makes a folder with these files, whose text is their path.
    fn folder(&self, files: &[&str]) -> PathBuf {
        let cwd = self.folder.path().join("app");
        for file in files {
            let path = cwd.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, file).unwrap();
        }
        cwd
    }

    /// The paths in a folder, those of folders end with a slash.
    fn entries(&self, cwd: &Path, folder: &str, left_out: &[String]) -> Vec<String> {
        let listing = self.files.entries(cwd, folder, left_out).unwrap();
        assert_eq!(listing.problems.len(), 0);
        let entries = listing.items.into_iter();
        entries
            .map(|it| it.path + if it.is_folder { "/" } else { "" })
            .collect()
    }
}

#[test]
fn a_folder_is_listed_one_level_at_a_time() {
    let test = start();
    let numbers = test.folder(&["f10.md", "f9.md", "F1.md"]);
    let in_order = ["F1.md", "f9.md", "f10.md"];
    assert_eq!(test.entries(&numbers, "", &[]), in_order);
    for name in in_order {
        fs::remove_file(numbers.join(name)).unwrap();
    }

    let cwd = test.folder(&["src/bin/a.rs", "src/b.rs", "B.md", "a.md"]);
    assert_eq!(test.entries(&cwd, "", &[]), ["src/", "a.md", "B.md"]);
    assert_eq!(test.entries(&cwd, "src", &[]), ["src/bin/", "src/b.rs"]);
    assert_eq!(test.entries(&cwd, "src/bin", &[]), ["src/bin/a.rs"]);
    let left_out = ["bin/".to_string(), "*.md".to_string()];
    assert_eq!(test.entries(&cwd, "", &left_out), ["src/"]);
    assert_eq!(test.entries(&cwd, "src", &left_out), ["src/b.rs"]);

    let error = |cwd: &Path, folder| {
        test.files
            .entries(cwd, folder, &[])
            .map(|it| it.items)
            .unwrap_err()
    };
    let gone = error(&cwd, "lib");
    assert!(matches!(&gone, Error::NotFound(path) if *path == cwd.join("lib")));
    let file = error(&cwd, "a.md");
    // The reason of the system is kept.
    assert_eq!(loadable::causes(&file).len(), 1, "{file:?}");
    assert!(matches!(error(&cwd.join("gone"), ""), Error::NotFound(_)));
}

/// The folders that are told as changed.
fn told(files: &LocalFiles) -> mpsc::Receiver<PathBuf> {
    let (sender, told) = mpsc::channel();
    let heard = files.changed();
    // The stream has no wait with a limit, the channel has.
    thread::spawn(move || {
        for cwd in futures::executor::block_on_stream(heard) {
            if sender.send(cwd).is_err() {
                return;
            }
        }
    });
    told
}

#[test]
fn changes_on_the_disk_are_told_and_then_known() {
    let test = start();
    let cwd = test.folder(&["a.md", "b.md"]);
    let told = told(&test.files);
    test.files.watch(Some(&cwd));
    // Who has read it before the watch has begun has to read it again.
    assert_eq!(told.recv_timeout(LIMIT).unwrap(), cwd);
    fs::remove_file(cwd.join("b.md")).unwrap();
    assert_eq!(told.recv_timeout(LIMIT).unwrap(), cwd);
    assert_eq!(test.entries(&cwd, "", &[]), ["a.md"]);
}

#[test]
fn only_the_last_folder_is_watched_once_it_is_there() {
    let test = start();
    let first = test.folder(&["a.md"]);
    let later = test.folder.path().join("later");
    let told = told(&test.files);
    test.files.watch(Some(&first));
    assert_eq!(told.recv_timeout(LIMIT).unwrap(), first);
    test.files.watch(Some(&later));
    // It waits for the watch, which there is none of.
    assert!(test.files.entries(&later, "", &[]).is_err());
    // The system can tell late of how the first was made.
    thread::sleep(Duration::from_secs(1));
    assert!(told.try_iter().all(|cwd| cwd == first));

    fs::create_dir(&later).unwrap();
    fs::write(first.join("b.md"), "").unwrap();
    test.entries(&later, "", &[]);
    // With the read of the folder its watch begins, and that of the first is over.
    assert_eq!(told.recv_timeout(LIMIT).unwrap(), later);
    fs::write(later.join("c.md"), "").unwrap();
    assert_eq!(told.recv_timeout(LIMIT).unwrap(), later);
}

#[test]
fn lines_come_by_their_numbers() {
    let test = start();
    let cwd = test.folder(&[]);
    fs::create_dir(&cwd).unwrap();
    fs::write(cwd.join("a.rs"), "one\r\ntwo\nthree").unwrap();
    let lines = test.files.lines(&cwd, "a.rs", &[3, 1, 1, 9, 0]).unwrap();
    assert_eq!(lines, ["three", "one", "one", "", ""]);
    let gone = test.files.lines(&cwd, "gone", &[1]).unwrap_err();
    assert!(matches!(gone, Error::NotFound(_)));
}
