//! What the copies answer over real folders.

use document::{Copies, LocalCopies};
use process::Environment;
use root::Roots;

#[test]
fn a_file_that_cannot_be_shown_says_why() {
    let folder = tempfile::tempdir().unwrap();
    paths::Directory::set_home(&folder.path().join("home")).unwrap();
    let cwd = folder.path().join("app");
    fs::create_dir_all(cwd.join("src")).unwrap();
    fs::write(cwd.join("src/a.rs"), "src/a.rs").unwrap();
    fs::write(cwd.join("a.bin"), [0xff, 0x00]).unwrap();
    // It takes no room on the disk.
    let big = fs::File::create(cwd.join("big.txt")).unwrap();
    big.set_len(100 * 1024 * 1024 + 1).unwrap();

    let copies = LocalCopies::new(Roots::new(root::IDLE, Environment::inherited()));
    let content = |path: &str| {
        let opened = copies.open(&cwd, path);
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
}
