//! The search in the files of a folder on the disk.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use process::Environment;
use root::Roots;
use search::{End, Error, FileMatches, Found, Id, LocalSearcher, Query, Searcher};

/// Far more than it takes on a busy computer.
const LIMIT: Duration = Duration::from_secs(20);

struct Test {
    folder: tempfile::TempDir,
    searcher: LocalSearcher,
    found: mpsc::Receiver<Found>,
}

/// With a home folder of its own, which there can be once in a process: nextest gives each test one.
fn start() -> Test {
    let folder = tempfile::tempdir().unwrap();
    paths::Directory::set_home(&folder.path().join("home")).unwrap();
    let searcher =
        LocalSearcher::new(Roots::new(root::IDLE, Environment::inherited()));
    let (sender, found) = mpsc::channel();
    let heard = searcher.found();
    // The stream has no wait with a limit, the channel has.
    thread::spawn(move || {
        for part in futures::executor::block_on_stream(heard) {
            if sender.send(part).is_err() {
                return;
            }
        }
    });
    Test {
        folder,
        searcher,
        found,
    }
}

impl Test {
    fn folder(&self, files: &[(&str, &str)]) -> PathBuf {
        let cwd = self.folder.path().join("app");
        for (path, text) in files {
            let path = cwd.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        cwd
    }

    /// Searches to the end.
    fn search(
        &self,
        cwd: &Path,
        query: &Query,
        left_out: &[String],
    ) -> (Vec<FileMatches>, End) {
        let id = Id::next();
        self.searcher.start(cwd, query, left_out, id).unwrap();
        let mut files = Vec::new();
        loop {
            let part = self.found.recv_timeout(LIMIT).unwrap();
            assert_eq!(part.search, id);
            files.extend(part.files);
            if let Some(end) = part.end {
                files.sort_by(|a, b| a.path.cmp(&b.path));
                return (files, end);
            }
        }
    }
}

fn plain(text: &str) -> Query {
    Query {
        text: text.to_string(),
        ..Query::default()
    }
}

fn paths(files: &[FileMatches]) -> Vec<&str> {
    files.iter().map(|it| it.path.as_str()).collect()
}

#[test]
fn files_are_listed_without_those_that_are_left_out() {
    let test = start();
    let files = [("src/b.rs", ""), ("a.md", ""), ("c.log", "")];
    let cwd = test.folder(&files);
    let listed = |left_out: &[String]| {
        let listing = test.searcher.paths(&cwd, left_out).unwrap();
        assert!(listing.problems.is_empty());
        listing.items
    };
    assert_eq!(listed(&[]), ["a.md", "c.log", "src/b.rs"]);
    assert_eq!(listed(&["*.log".to_string()]), ["a.md", "src/b.rs"]);
}

#[test]
fn a_text_is_found_with_its_place() {
    let test = start();
    let files = [
        ("src/b.rs", "one\nčau Kůň\n"),
        ("a.md", "kůň"),
        ("c.log", "kůň"),
    ];
    let cwd = test.folder(&files);
    let (found, end) = test.search(&cwd, &plain("kůň"), &["*.log".to_string()]);
    assert_eq!((paths(&found), end), (vec!["a.md", "src/b.rs"], End::All));
    let line = &found[1].lines[0];
    assert_eq!((line.line, line.first()), (2, (5, 3)));

    let exact = Query {
        is_case_sensitive: true,
        ..plain("Kůň")
    };
    assert_eq!(paths(&test.search(&cwd, &exact, &[]).0), ["src/b.rs"]);
}

#[test]
fn a_wrong_expression_ends_the_search_and_says_why() {
    let test = start();
    let cwd = test.folder(&[("a.md", "(")]);
    let wrong = Query {
        is_regex: true,
        ..plain("(")
    };
    let (found, end) = test.search(&cwd, &wrong, &[]);
    assert_eq!(paths(&found), [""; 0]);
    assert!(matches!(end, End::BadPattern(reason) if !reason.is_empty()));
}

#[test]
fn a_folder_that_is_gone_is_told_by_its_name() {
    let test = start();
    let gone = test.folder.path().join("gone");
    let error = test.searcher.paths(&gone, &[]).unwrap_err();
    assert!(
        matches!(&error, Error::NoFolder(cwd) if *cwd == gone),
        "{error:?}"
    );
    let error = test
        .searcher
        .start(&gone, &plain("a"), &[], Id::next())
        .unwrap_err();
    assert!(matches!(error, Error::NoFolder(_)), "{error:?}");
}
