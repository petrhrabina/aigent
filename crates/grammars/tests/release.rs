//! The way of a release from a server to the colours: with a small grammar, on loopback.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails by a panic, in its helpers too"
)]

use std::fs;
use std::path::Path;

use grammars::test_support::{Answer, LANGUAGE, Server};
use grammars::{Grammars, NoGrammar};
use language::Language;

fn small() -> &'static Language {
    Language::called(LANGUAGE).unwrap()
}

/// What is in the folder of grammars, hidden files too.
fn left_in(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let names = entries.map(|it| it.unwrap().file_name().into_string().unwrap());
    names.collect()
}

fn reason(grammars: &Grammars) -> (String, bool) {
    match grammars.load(small()) {
        Err(NoGrammar::NotDownloaded { reason, is_new }) => (reason, is_new),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_release_is_downloaded_once_and_only_for_who_needs_it() {
    let folder = tempfile::tempdir().unwrap();
    let server = Server::new(Answer::Whole);
    let grammars = Grammars::new(folder.path().join("grammars"), server.release());
    let rust = Language::called("rust").unwrap();
    assert!(matches!(grammars.load(rust), Err(NoGrammar::Unknown)));
    assert_eq!(server.asked(), 0);

    // Two files at once wait for one download.
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| grammars.load(small()).unwrap());
        }
    });
    let next_run = Grammars::new(folder.path().join("grammars"), server.release());
    let loaded = next_run.load(small()).unwrap();
    assert_eq!(server.asked(), 1);
    assert_eq!(left_in(&folder.path().join("grammars")), ["test"]);
    let release = folder.path().join("grammars/test");
    assert_eq!(fs::read_dir(&release).unwrap().count(), 2);
    assert!(!release.join("queries/ron/indents.scm").exists());

    let [grammar] = &loaded[..] else {
        panic!("{loaded:?}");
    };
    assert_eq!(grammar.of, small());
    // The colours have the names of the kit, and the ones it inherits are there.
    for colour in [
        "@number.constant",
        "@property.variable",
        "@string",
        "@comment",
    ] {
        assert!(grammar.highlights.contains(colour), "{colour}");
    }
    // A language that nobody knows is left out of the injections.
    assert!(grammar.injections.contains(r#""json""#));
    assert!(!grammar.injections.contains(r#""comment""#));

    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&grammar.language).unwrap();
    let tree = parser.parse(r#"(a 1 "b") // c"#, None).unwrap();
    assert_eq!(
        tree.root_node().to_sexp(),
        "(file (list (word) (number) (string)) (comment))"
    );
}

#[test]
fn a_download_that_fails_leaves_nothing_behind_and_is_not_repeated() {
    for (answer, told, asked) in [
        (Answer::CutOff, "was not downloaded", 1),
        (Answer::Other, "is another file than it should be", 1),
        (Answer::Nobody, "was not downloaded", 0),
    ] {
        let folder = tempfile::tempdir().unwrap();
        let server = Server::new(answer);
        let grammars = Grammars::new(folder.path().into(), server.release());
        let (first, is_new) = reason(&grammars);
        assert!(first.contains(told), "{first}");
        assert!(is_new);
        // The next files learn of it without a new try.
        assert_eq!(reason(&grammars), (first, false));
        assert_eq!(server.asked(), asked);
        assert_eq!(left_in(folder.path()), Vec::<String>::new());

        let better = Server::new(Answer::Whole);
        let next_run = Grammars::new(folder.path().into(), better.release());
        assert_eq!(next_run.load(small()).unwrap().len(), 1);
    }
}

#[test]
fn a_language_that_the_release_lacks_or_has_broken_does_not_hurt_the_others() {
    let folder = tempfile::tempdir().unwrap();
    let server = Server::new(Answer::Whole);
    let grammars = Grammars::new(folder.path().into(), server.release());
    let vue = Language::called("vue").unwrap();
    let broken = |language| match grammars.load(language) {
        Err(NoGrammar::Broken { reason }) => reason,
        other => panic!("{other:?}"),
    };
    assert!(broken(vue).contains("cannot be loaded"));
    grammars.load(small()).unwrap();

    let query = folder.path().join("test/queries/ron/highlights.scm");
    fs::write(&query, "(no_such_node) @string").unwrap();
    assert!(broken(small()).contains("no_such_node"));
    fs::remove_file(&query).unwrap();
    assert!(broken(small()).contains("cannot be read"));
}

#[test]
fn a_folder_that_an_older_download_has_left_is_removed_by_the_next_one() {
    let folder = tempfile::tempdir().unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
    for (name, is_old) in [(".part-old", true), (".part-new", false), ("mine", true)]
    {
        let path = folder.path().join(name);
        fs::create_dir(&path).unwrap();
        if is_old {
            fs::File::open(path).unwrap().set_modified(old).unwrap();
        }
    }
    let server = Server::new(Answer::Whole);
    let grammars = Grammars::new(folder.path().into(), server.release());
    grammars.load(small()).unwrap();
    let mut left = left_in(folder.path());
    left.sort();
    // The other one can be of a process that still downloads.
    assert_eq!(left, [".part-new", "mine", "test"]);
}
