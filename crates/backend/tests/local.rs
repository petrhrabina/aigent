//! The backend over real folders: what it answers.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::path::PathBuf;

use backend::LocalBackend;
use domain::{Backend, ErrorKind, Feature};
use store::Store;

struct Test {
    folder: tempfile::TempDir,
    backend: LocalBackend,
}

/// A backend with a home folder of its own, which it can have once in a process: nextest gives each
/// test one.
fn start() -> Test {
    let folder = tempfile::tempdir().unwrap();
    paths::Directory::set_home(&folder.path().join("home")).unwrap();
    let backend = LocalBackend::new(open_store());
    Test { folder, backend }
}

fn open_store() -> Store {
    Store::open(&paths::Directory::database_path().unwrap()).unwrap()
}

impl Test {
    /// Makes a folder with these files, whose text is their path.
    fn folder(&self, name: &str, files: &[&str]) -> PathBuf {
        let cwd = self.folder.path().join(name);
        fs::create_dir(&cwd).unwrap();
        for file in files {
            let path = cwd.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, file).unwrap();
        }
        cwd
    }
}

#[test]
fn a_file_that_cannot_be_shown_says_why() {
    let test = start();
    let cwd = test.folder("app", &["src/a.rs"]);
    fs::write(cwd.join("a.bin"), [0xff, 0x00]).unwrap();
    // It takes no room on the disk.
    let big = fs::File::create(cwd.join("big.txt")).unwrap();
    big.set_len(100 * 1024 * 1024 + 1).unwrap();

    let content = |path: &str| {
        let opened = test.backend.open_document(&cwd, path);
        opened.map(|opened| opened.text)
    };
    assert_eq!(content("src/a.rs").unwrap(), "src/a.rs");
    for (path, kind, message) in [
        ("a.bin", ErrorKind::Refused, "a.bin is not a text file"),
        (
            "big.txt",
            ErrorKind::Refused,
            "big.txt is too big to open, it has 101 MB and the limit is 100 MB",
        ),
        ("src", ErrorKind::Refused, "src is not a file"),
        ("b.rs", ErrorKind::NotFound, "The file b.rs does not exist"),
    ] {
        let error = content(path).unwrap_err();
        assert_eq!((error.kind, error.message.as_str()), (kind, message));
    }
}

#[test]
fn what_is_not_offered_is_an_error_of_its_own() {
    let test = start();
    assert!(test.backend.offers(Feature::Files));
    assert!(test.backend.workflows().is_none());
    assert!(!test.backend.offers(Feature::Threads));
    let error = test.backend.profiles().unwrap_err();
    assert_eq!(error.kind, ErrorKind::NotOffered);
    assert_eq!(error.message, "Not available yet: profiles");
}
