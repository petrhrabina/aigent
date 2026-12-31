//! The real language servers over a small project, for a check by hand. The plugins are copied to a
//! home folder of the test, so nothing of the user is written:
//!
//! ```sh
//! AIGENT_TEST_PLUGINS=<a folder with plugins> cargo nextest run --run-ignored only \
//!     -p document -E 'test(programs::)' --no-capture
//! ```

use std::path::Path;

use lsp::{Abilities, Error, FilesEdit, LanguageServers, Utf16Position};
use process::Environment;

use super::*;

/// Reading a project and its standard library takes a while.
const LIMIT: Duration = Duration::from_secs(60);

fn copy(from: &Path, to: &Path) {
    let plugins = Environment::inherited()
        .command("cp")
        .args(["-R".as_ref(), from.as_os_str(), to.as_os_str()])
        .status();
    assert!(plugins.unwrap().success());
}

/// Waits for the answer in the time of the clock on the wall.
fn wait<T: Send + 'static>(
    asked: std::result::Result<lsp::Asked<T>, lsp::CopyEnded>,
) -> std::result::Result<T, Error> {
    let asked = asked.map_err(|_| Error::Ended)?;
    let (sender, end) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // The test may have given up.
        sender
            .send(futures::executor::block_on(asked))
            .unwrap_or(());
    });
    end.recv_timeout(LIMIT).expect("no answer in time")
}

/// Asks until the answer is there: a server that still reads the project has none.
fn ask<T: Send + 'static>(
    what: &str,
    copy: &dyn LanguageServers,
    question: impl Fn(
        &dyn LanguageServers,
    ) -> std::result::Result<lsp::Asked<T>, lsp::CopyEnded>,
    is_there: impl Fn(&T) -> bool,
) -> T {
    let started = std::time::Instant::now();
    loop {
        let asked = std::time::Instant::now();
        let answer = wait(question(copy));
        if let Err(error) = &answer {
            println!("{what}: {error:?}");
        }
        if let Ok(answer) = answer
            && is_there(&answer)
        {
            println!(
                "{what}: in {:?}, {:?} after the first question",
                asked.elapsed(),
                started.elapsed()
            );
            return answer;
        }
        assert!(started.elapsed() < LIMIT, "{what} has not come");
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn at(line: u32, column: u32) -> Utf16Position {
    Utf16Position { line, column }
}

/// The texts of the edit by the files.
fn places(edit: &FilesEdit) -> Vec<(&str, usize)> {
    let files = edit.files.iter();
    let mut all: Vec<_> = files
        .map(|it| (it.path.as_str(), it.changes.len()))
        .collect();
    all.sort_unstable();
    all
}

struct Project {
    _folder: tempfile::TempDir,
    capture: Capture,
    copies: LocalCopies,
    cwd: PathBuf,
}

impl Project {
    fn new(name: &str, plugin: &str, files: &[(&str, &str)]) -> Self {
        let plugins = std::env::var_os("AIGENT_TEST_PLUGINS")
            .expect("AIGENT_TEST_PLUGINS says where the plugins are");
        let folder = tempfile::tempdir().unwrap();
        paths::Directory::set_home(&folder.path().join("home")).unwrap();
        let to = paths::Directory::plugins_directory().unwrap();
        copy(&Path::new(&plugins).join(plugin), &to);
        let cwd = folder.path().join("app");
        for (path, text) in files {
            let path = cwd.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self {
            capture: capture_all_threads(name),
            copies: LocalCopies::new(
                Roots::new(root::IDLE, Environment::inherited()),
                Watches::new().unwrap(),
                OpenFiles::default(),
            ),
            cwd: cwd.canonicalize().unwrap(),
            _folder: folder,
        }
    }

    fn ask_all(&self, path: &str, place: &Places) {
        let opened = self.copies.open(&self.cwd, path).unwrap();
        let copy = opened.copy.servers();
        let can: Abilities = ask(
            "abilities",
            copy,
            |it| it.abilities(),
            |it| it.completes && it.renames,
        );
        println!("{can:#?}");

        let hover = ask("hover", copy, |it| it.hover(place.call), Option::is_some);
        println!("{}", hover.unwrap().markdown);
        let found = ask(
            "definitions",
            copy,
            |it| it.definitions(place.call),
            |it| !it.is_empty(),
        );
        println!("{found:?}");
        assert_eq!(found[0].path, place.defined_in);
        let marks = ask(
            "highlights",
            copy,
            |it| it.highlights(place.call),
            |it| !it.is_empty(),
        );
        println!("{} places", marks.len());
        let help = ask(
            "signatures",
            copy,
            |it| it.signatures(place.arguments, Some("(".into())),
            Option::is_some,
        );
        println!("{}", help.unwrap().items[0].label);
        let colours = ask("colours", copy, |it| it.colours(), |it| !it.is_empty());
        println!("{} names", colours.len());
        let hints = ask("hints", copy, |it| it.hints(), |_| true);
        println!("{hints:?}");
        let rename = ask(
            "rename",
            copy,
            |it| it.rename(place.call, "assist"),
            // A server of TypeScript keeps the name elsewhere and writes `helper as assist`.
            |it| !it.files.is_empty(),
        );
        println!("{:?}", places(&rename));

        let list = ask(
            "completions",
            copy,
            |it| it.complete(place.unknown, None),
            |it| it.items.iter().any(|it| it.label.starts_with(place.import)),
        );
        let item = list.items.iter().find(|it| {
            it.label.starts_with(place.import) && it.additional.is_none()
        });
        println!("{} items, one of them {item:?}", list.items.len());
        if let Some(item) = item {
            let import = ask(
                "import",
                copy,
                |it| it.resolve_completion(&item.item),
                |_| true,
            );
            println!("{import:?}");
        }
        let actions = ask(
            "actions",
            copy,
            |it| it.actions(place.unknown..place.unknown, Vec::new()),
            |it| !it.is_empty(),
        );
        for action in &actions {
            let steps = ask(
                "action",
                copy,
                |it| it.resolve_action(&action.item),
                |_| true,
            );
            let files = steps.edit.as_ref().map(places);
            let has_command = steps.command.is_some();
            println!("{}: {files:?}, command {has_command}", action.title);
        }
        // The window asks for the import only once the word is in the text.
        if let Some(item) = item {
            let whole = format!("{};\n", item.text);
            let text = opened.text.replace(place.word, &whole);
            assert_ne!(text, opened.text);
            opened.copy.replace(text, opened.revision + 1).unwrap();
            let import = ask(
                "late import",
                copy,
                |it| it.resolve_completion(&item.item),
                |_| true,
            );
            println!("{import:?}");
            assert_ne!(import, [] as [lsp::TextChange; 0]);
        }
        self.capture.expect_errors(&[]);
    }
}

struct Places {
    /// A call of the function that another file defines, and the place behind its bracket.
    call: Utf16Position,
    arguments: Utf16Position,
    defined_in: &'static str,
    /// The end of a word that is not imported, and what it is a start of.
    unknown: Utf16Position,
    /// The line around it from the word on.
    word: &'static str,
    import: &'static str,
}

#[test]
#[ignore = "it needs plugins and a server, see the top of the file"]
fn rust_analyzer() {
    let main = "mod lib_b;\n\nfn main() {\n    let one = lib_b::helper(1);\n    \
        let map = HashMa\n}\n";
    let project = Project::new(
        "programs-rust",
        "dzhou121.lapce-rust",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"small\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            ),
            ("src/main.rs", main),
            (
                "src/lib_b.rs",
                "/// Adds *one*.\npub fn helper(a: u32) -> u32 {\n    a + 1\n}\n",
            ),
        ],
    );
    project.ask_all(
        "src/main.rs",
        &Places {
            call: at(3, 23),
            arguments: at(3, 28),
            defined_in: "src/lib_b.rs",
            unknown: at(4, 20),
            word: "HashMa\n",
            import: "HashMap",
        },
    );
}

#[test]
#[ignore = "it needs plugins and a server, see the top of the file"]
fn typescript_language_server() {
    let project = Project::new(
        "programs-typescript",
        "panekj.lapce-typescript",
        &[
            ("package.json", "{ \"name\": \"small\" }\n"),
            (
                "tsconfig.json",
                "{ \"compilerOptions\": { \"strict\": true } }\n",
            ),
            (
                "a.ts",
                "import { helper } from \"./b\";\n\nconst one = helper(1);\nconst two = other;\n",
            ),
            (
                "b.ts",
                "/** Adds *one*. */\nexport function helper(a: number): number {\n  return a + 1;\n}\nexport const otherOne = 2;\n",
            ),
        ],
    );
    project.ask_all(
        "a.ts",
        &Places {
            call: at(2, 14),
            arguments: at(2, 19),
            defined_in: "b.ts",
            unknown: at(3, 17),
            word: "other;\n",
            import: "otherOne",
        },
    );
}
