//! A language server that is strict about the protocol: it keeps the text only by what it is told,
//! and marks each `BAD` in it. As `rust-analyzer` does with the words of `cargo check`, it adds what
//! it has found on the disk, each `OLD`, always in the places from the start.
//!
//! It is this very program, started by a volt over a script, see [`the_server`].

use std::io::{BufRead, BufReader, Write};
use std::path::Path;

use plugin::test_support::volt_that;
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::TestRunner;
use serde_json::{Value, json};

use super::*;

const FOLDER: &str = "AIGENT_TEST_SERVER";

/// The folder of the volt, which the server writes to and reads from.
pub(crate) struct Server(PathBuf);

impl Server {
    /// Installs a volt for Rust that starts the server. It has to be there before the first
    /// file is open.
    pub(crate) fn install() -> Self {
        let folder = paths::Directory::plugins_directory().unwrap().join("volt");
        fs::create_dir(&folder).unwrap();
        fs::write(
            folder.join("volt.toml"),
            "name = \"volt\"\nversion = \"0.1.0\"\nauthor = \"test\"\n\
             display-name = \"Volt\"\ndescription = \"\"\nwasm = \"volt.wat\"\n\
             [activation]\nlanguage = [\"rust\"]\n",
        )
        .unwrap();
        // What a test prints is no part of the protocol, the server has the third output.
        let script = folder.join("server");
        let program = std::env::current_exe().unwrap();
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nexport {FOLDER}=\"{}\"\n\
                 exec \"{}\" --exact server::the_server 3>&1 >/dev/null\n",
                folder.display(),
                program.display()
            ),
        )
        .unwrap();
        let start = json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "host/startLspServer",
            "params": {
                "serverUri": format!("file://{}", script.display()),
                "serverArgs": [],
                "documentSelector": [{ "language": "rust" }],
                "options": null,
            },
        })
        .to_string();
        let then = format!(
            "(call $write (i32.const 1) (i32.const 5000) (i32.const {}))
             (call $host_handle_rpc)",
            start.len()
        );
        let texts = [(5000, start.as_str())];
        let volt = volt_that("wasi_snapshot_preview1", 1, &texts, &then);
        fs::write(folder.join("volt.wat"), volt).unwrap();
        Self(folder)
    }

    /// The text as the server has it, and its version. `None` before a document was opened.
    pub(crate) fn seen(&self) -> Option<DocumentText> {
        let seen = fs::read(self.0.join("seen")).ok()?;
        let seen: Value = serde_json::from_slice(&seen).unwrap();
        Some(DocumentText {
            text: seen["text"].as_str().unwrap().to_string(),
            revision: seen["version"].as_u64().unwrap(),
        })
    }

    /// What it says that it can do, and its answers by the methods. An answer is the result, or one of
    /// `$never`, `$late` with one that it sends after the question was given up, `$die`, and `$edit`
    /// with an edit that it asks for first. Of the one with `$outdated` it says so many times that the text has
    /// changed, and then it gives `$then`. To the others it answers `null`. `$progress` is a list of
    /// what it says of a work of its own once it runs. With `$says` it logs each message that it is given.
    pub(crate) fn script(&self, capabilities: &Value, answers: &Value) {
        let script = json!({ "capabilities": capabilities, "answers": answers });
        fs::write(self.0.join("script"), script.to_string()).unwrap();
    }

    /// The messages with this method that it has got. `$applied` are the answers to its edits.
    pub(crate) fn asked(&self, method: &str) -> Vec<Value> {
        let asked = fs::read_to_string(self.0.join("asked")).unwrap_or_default();
        // The last line can be a half of a message.
        let whole = asked.split_inclusive('\n').filter(|it| it.ends_with('\n'));
        whole
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|message| message["method"] == method)
            .collect()
    }

    /// What it was told of the text, in order: the methods without `textDocument/`.
    fn told(&self) -> Vec<String> {
        let asked = fs::read_to_string(self.0.join("asked")).unwrap_or_default();
        let messages = asked.lines().filter_map(|line| {
            // The last line can be a half of a message.
            let message = serde_json::from_str::<Value>(line).ok()?;
            let method = message["method"].as_str()?;
            Some(method.strip_prefix("textDocument/")?.to_string())
        });
        messages.collect()
    }

    /// While it is quiet it follows the text and says nothing.
    fn be_quiet(&self, is_quiet: bool) {
        let quiet = self.0.join("quiet");
        if is_quiet {
            fs::write(quiet, "").unwrap();
        } else {
            fs::remove_file(quiet).unwrap();
        }
    }
}

/// The server, when the script starts it. As a test it has nothing to do.
#[test]
fn the_server() {
    let Some(folder) = std::env::var_os(FOLDER) else {
        return;
    };
    let folder = Path::new(&folder);
    let mut input = BufReader::new(std::io::stdin());
    let mut output = fs::File::options().write(true).open("/dev/fd/3").unwrap();
    let (mut text, mut on_disk) = (String::new(), Vec::new());
    let mut script = Script::read(folder);
    while let Some(mut message) = read(&mut input) {
        // An answer to the edit that it has asked for.
        if message["method"].is_null() {
            message["method"] = "$applied".into();
        }
        script.act(&message, &mut output);
        let params = &message["params"];
        let document = &params["textDocument"];
        match message["method"].as_str() {
            Some("initialize") => {
                // As a real one, which has much to read first.
                while folder.join("busy").exists() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let sync = json!({ "openClose": true, "change": 2, "save": true });
                let mut result = json!({ "capabilities": script.capabilities });
                result["capabilities"]["textDocumentSync"] = sync;
                let id = &message["id"];
                let answer = json!({ "jsonrpc": "2.0", "id": id, "result": result });
                write(&mut output, &answer);
            }
            Some("initialized") => {
                let works = script.answers["$progress"].as_array();
                for value in works.into_iter().flatten() {
                    let params = json!({ "token": "work", "value": value });
                    let method = "$/progress";
                    let message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
                    write(&mut output, &message);
                }
            }
            Some("exit") => return,
            Some("textDocument/didOpen") => {
                text = document["text"].as_str().unwrap().to_string();
                on_disk = marks(&text, "OLD", "rustc");
                look(folder, document, &text, &on_disk, &mut output);
            }
            Some("textDocument/didChange") => {
                for change in params["contentChanges"].as_array().unwrap() {
                    let new = change["text"].as_str().unwrap();
                    let range = &change["range"];
                    let range = if range.is_null() {
                        0..text.len()
                    } else {
                        offset(&text, &range["start"])..offset(&text, &range["end"])
                    };
                    text.replace_range(range, new);
                }
                look(folder, document, &text, &on_disk, &mut output);
            }
            _ => {}
        }
    }
}

/// What the server does with the questions.
struct Script {
    capabilities: Value,
    answers: Value,
    asked: fs::File,
    /// The answers that it sends once the question with this id is given up.
    late: Vec<(Value, Value)>,
    /// How many questions it has refused, as the text has changed.
    refused: u64,
    /// The command that waits for its edit.
    command: Value,
}

impl Script {
    fn read(folder: &Path) -> Self {
        let script = fs::read_to_string(folder.join("script"));
        let script = script.unwrap_or_else(|_| "{}".to_string());
        let mut script: Value = serde_json::from_str(&script).unwrap();
        let capabilities = script["capabilities"].take();
        let mut asked = fs::File::options();
        Self {
            capabilities: if capabilities.is_null() {
                json!({})
            } else {
                capabilities
            },
            answers: script["answers"].take(),
            asked: asked
                .create(true)
                .append(true)
                .open(folder.join("asked"))
                .unwrap(),
            late: Vec::new(),
            refused: 0,
            command: Value::Null,
        }
    }

    fn act(&mut self, message: &Value, output: &mut impl Write) {
        if !self.answers["$says"].is_null() {
            // As those do that log what they were given.
            for text in ["it has read all", &format!("it was given {message}")] {
                let params = json!({ "type": 4, "message": text });
                let method = "window/logMessage";
                let said =
                    json!({ "jsonrpc": "2.0", "method": method, "params": params });
                write(output, &said);
            }
        }
        // One write, so that a reader never sees two halves in turn.
        let line = format!("{message}\n");
        self.asked.write_all(line.as_bytes()).unwrap();
        let (method, id) = (message["method"].as_str().unwrap(), &message["id"]);
        let answer = |id: &Value, result: &Value| json!({ "jsonrpc": "2.0", "id": id, "result": result });
        if method == "$/cancelRequest" {
            let id = &message["params"]["id"];
            if let Some(at) = self.late.iter().position(|(of, _)| of == id) {
                let (id, result) = self.late.remove(at);
                write(output, &answer(&id, &result));
            }
            return;
        }
        if method == "$applied" {
            write(output, &answer(&self.command, &Value::Null));
            return;
        }
        if id.is_null() || method == "initialize" {
            return;
        }
        let result = &self.answers[method];
        if !result["$never"].is_null() {
        } else if !result["$die"].is_null() {
            std::process::exit(1);
        } else if !result["$late"].is_null() {
            self.late.push((id.clone(), result["$late"].clone()));
        } else if !result["$edit"].is_null() {
            self.command = id.clone();
            let ask = json!({
                "jsonrpc": "2.0",
                "id": "edit",
                "method": "workspace/applyEdit",
                "params": { "edit": result["$edit"] },
            });
            write(output, &ask);
        } else if result["$outdated"].as_u64() > Some(self.refused) {
            self.refused += 1;
            let error = json!({ "code": -32801, "message": "content modified" });
            let refusal = json!({ "jsonrpc": "2.0", "id": id, "error": error });
            write(output, &refusal);
        } else if !result["$then"].is_null() {
            write(output, &answer(id, &result["$then"]));
        } else {
            write(output, &answer(id, result));
        }
    }
}

fn read(input: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).unwrap() == 0 {
            return None;
        }
        match line.trim().split_once(": ") {
            Some(("Content-Length", value)) => length = value.parse().ok(),
            Some(_) => {}
            None => break,
        }
    }
    let mut message = vec![0; length.unwrap()];
    input.read_exact(&mut message).unwrap();
    Some(serde_json::from_slice(&message).unwrap())
}

fn write(output: &mut impl Write, message: &Value) {
    let message = message.to_string();
    write!(output, "Content-Length: {}\r\n\r\n{message}", message.len()).unwrap();
}

fn marks(text: &str, word: &str, source: &str) -> Vec<Value> {
    let found = text.match_indices(word);
    let marks = found.map(|(start, word)| {
        json!({
            "range": {
                "start": position(text, start),
                "end": position(text, start + word.len()),
            },
            "severity": 1,
            "source": source,
            "message": "it is bad",
        })
    });
    marks.collect()
}

/// Writes down what it has, and tells of all that is wrong with it.
fn look(
    folder: &Path,
    document: &Value,
    text: &str,
    on_disk: &[Value],
    output: &mut impl Write,
) {
    let version = &document["version"];
    let seen = json!({ "version": version, "text": text }).to_string();
    // A half of the file must not be read.
    fs::write(folder.join("new"), seen).unwrap();
    fs::rename(folder.join("new"), folder.join("seen")).unwrap();
    if folder.join("quiet").exists() {
        return;
    }
    let diagnostics = [&marks(text, "BAD", "strict"), on_disk].concat();
    let params = json!({
        "uri": document["uri"],
        "version": version,
        "diagnostics": diagnostics,
    });
    let method = "textDocument/publishDiagnostics";
    let message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
    write(output, &message);
}

/// The lines by the protocol: `\n`, `\r\n` and `\r` alone end one. Without their ends.
fn lines(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let (mut lines, mut start, mut at) = (Vec::new(), 0, 0);
    while at < bytes.len() {
        let end = match &bytes[at..] {
            [b'\r', b'\n', ..] => 2,
            [b'\r' | b'\n', ..] => 1,
            _ => 0,
        };
        if end > 0 {
            lines.push(start..at);
            start = at + end;
        }
        at += end.max(1);
    }
    lines.push(start..bytes.len());
    lines
}

/// A column past the end of the line is its end, as the protocol says. A line that is not there or
/// a place inside of a character is a mistake of the client.
fn offset(text: &str, position: &Value) -> usize {
    let number =
        |name: &str| usize::try_from(position[name].as_u64().unwrap()).unwrap();
    let line = lines(text)[number("line")].clone();
    let mut left = number("character");
    for (at, character) in text[line.clone()].char_indices() {
        if left == 0 {
            return line.start + at;
        }
        left = left.checked_sub(character.len_utf16()).unwrap();
    }
    line.end
}

fn position(text: &str, offset: usize) -> Value {
    let lines = lines(text);
    let line = lines.iter().rposition(|line| line.start <= offset).unwrap();
    let before = &text[lines[line].start..offset];
    json!({ "line": line, "character": before.encode_utf16().count() })
}

impl Test {
    /// Waits for what comes by itself, and hears of it.
    pub(crate) fn wait_for(
        &self,
        open: &Open,
        cx: &mut TestAppContext,
        what: &str,
        mut is_there: impl FnMut(&mut TestAppContext) -> bool,
    ) {
        let started = std::time::Instant::now();
        loop {
            self.hear(open, cx);
            if is_there(cx) {
                return;
            }
            assert!(started.elapsed() < Duration::from_secs(20), "no {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Open {
    /// The parts of the text that the editor underlines.
    fn underlined(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| {
            let editor = self.editor.read(cx);
            let marks = editor.diagnostics().unwrap().iter();
            marks
                .map(|mark| editor.text().slice(mark.range.clone()).to_string())
                .collect()
        })
    }
}

/// The server starts while the user already writes, so its first text is one of the later ones.
#[gpui_kit::test]
fn a_server_sees_the_text_of_the_editor(cx: &mut TestAppContext) {
    let test = Test::plain("document-server", cx);
    let server = Server::install();
    let busy = server.0.join("busy");
    fs::write(&busy, "").unwrap();
    let open = test.open("fn main() {}\r\n", cx);
    let mut runner = TestRunner::deterministic();
    let mut write_some = |cx: &mut TestAppContext| {
        let acts = prop::collection::vec(properties::act(), 1..8);
        for _ in 0..50 {
            let acts = acts.new_tree(&mut runner).unwrap().current();
            test.act(&open, &acts, cx);
        }
    };
    write_some(cx);
    assert_eq!(server.seen(), None);
    // While it takes its first text, and with it running.
    fs::remove_file(busy).unwrap();
    write_some(cx);
    test.wait_for(&open, cx, "first text", |_| server.seen().is_some());
    write_some(cx);
    test.assert_same(&open, cx);
    let copy = test.copy();
    test.wait_for(&open, cx, "last text", |_| {
        server.seen().is_some_and(|it| it.revision == copy.revision)
    });
    assert_eq!(server.seen(), Some(copy));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_diagnostic_comes_and_moves_with_its_text(cx: &mut TestAppContext) {
    let test = Test::new("document-diagnostic", cx);
    let server = Server::install();
    let open = test.open("// é😀\r\nlet a😀 = BAD; BAD\n", cx);
    let underlined = |cx: &mut TestAppContext| open.underlined(cx);
    test.wait_for(&open, cx, "diagnostic", |cx| {
        underlined(cx) == ["BAD", "BAD"]
    });
    // The kit draws them.
    test.draw(cx);

    // From now on only what is written moves them.
    server.be_quiet(true);
    let first = |cx: &mut TestAppContext| {
        cx.update(|cx| open.editor.read(cx).text().to_string().find("BAD"))
            .unwrap()
    };
    // Before it: a line above, and text right in front of it on its line.
    test.caret(&open, 0, cx);
    test.write(&open, "// ěš\n\n", cx);
    assert_eq!(underlined(cx), ["BAD", "BAD"]);
    let at = first(cx);
    test.caret(&open, at, cx);
    test.write(&open, "😀 ", cx);
    assert_eq!(underlined(cx), ["BAD", "BAD"]);
    // Inside of it.
    let at = first(cx);
    test.caret(&open, at + 1, cx);
    test.write(&open, "é", cx);
    assert_eq!(underlined(cx), ["BéAD", "BAD"]);
    test.run(Backspace, cx);
    assert_eq!(underlined(cx), ["BAD", "BAD"]);
    // After it, right beside it.
    test.caret(&open, at + 3, cx);
    test.write(&open, "x\n", cx);
    assert_eq!(underlined(cx), ["BAD", "BAD"]);
    // A dead key: nothing blinks while the letter is composed, nor once it is written.
    for text in ["´", "é"] {
        test.edit(&open, cx, |editor, window, cx| {
            editor.replace_and_mark_text_in_range(None, text, None, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(underlined(cx), ["BAD", "BAD"], "with {text}");
    }
    test.write(&open, "é", cx);
    assert_eq!(underlined(cx), ["BAD", "BAD"]);
    // Its text is gone, and comes back without it until the server says so.
    test.edit(&open, cx, |editor, _, cx| {
        editor.set_selected_range(at..at + 3, cx);
    });
    test.run(Backspace, cx);
    assert_eq!(underlined(cx), ["BAD"]);
    test.run(Undo, cx);
    assert_eq!(underlined(cx), ["BAD"]);

    // The server speaks again, and of a text that is older than what is written meanwhile.
    server.be_quiet(false);
    test.caret(&open, 0, cx);
    test.write(&open, " ", cx);
    let revision = test.copy().revision;
    test.write(&open, "// new\n", cx);
    test.wait_for(&open, cx, "word of the change", |_| {
        server.seen().is_some_and(|it| it.revision > revision)
    });
    test.wait_for(&open, cx, "both again", |cx| {
        underlined(cx) == ["BAD", "BAD"]
    });
    test.assert_same(&open, cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn what_a_tool_has_read_from_the_disk_moves_too(cx: &mut TestAppContext) {
    let test = Test::new("document-disk", cx);
    let server = Server::install();
    let open = test.open("let a = 1;\nOLD; OLD\n", cx);
    let underlined = |cx: &mut TestAppContext| open.underlined(cx);
    test.wait_for(&open, cx, "diagnostic", |cx| {
        underlined(cx) == ["OLD", "OLD"]
    });
    // The server says the same places over and over, of a text that has none of this.
    for text in ["/", "/", " BAD 😀", "\n", "\n"] {
        test.caret(&open, 0, cx);
        test.write(&open, text, cx);
        let revision = test.copy().revision;
        test.wait_for(&open, cx, "word of the change", |_| {
            server.seen().is_some_and(|it| it.revision == revision)
        });
    }
    test.wait_for(&open, cx, "all", |cx| {
        underlined(cx) == ["BAD", "OLD", "OLD"]
    });
    test.capture.expect_errors(&[]);
}

/// What is written and asked while a save runs waits for its turn, so an answer is about the text that
/// was there when it was asked for.
#[gpui_kit::test]
fn a_server_hears_of_all_in_the_order_it_was_done(cx: &mut TestAppContext) {
    let test = Test::plain("document-order", cx);
    let server = Server::install();
    server.script(&json!({ "hoverProvider": true }), &json!({}));
    fs::write(test.cwd.join(FILE), "fn main() {}\n").unwrap();
    let copy = test.copies.open(&test.cwd, FILE).unwrap().copy;
    let wait_for = |count: usize| {
        let started = std::time::Instant::now();
        while server.told().len() < count {
            assert!(started.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        }
        server.told()
    };
    assert_eq!(wait_for(1), ["didOpen"]);
    let write = |revision: u64| {
        let edit = DocumentEdit {
            range: 0..0,
            text: "/".to_string(),
            length_before: 11 + usize::try_from(revision).unwrap(),
        };
        copy.change(vec![edit], revision).unwrap();
    };
    // Nothing of it waits.
    write(2);
    let saved = copy.save(2).unwrap();
    write(3);
    let asked = copy.servers().hover(lsp::Utf16Position::default()).unwrap();
    write(4);
    let changes = ["didOpen", "didChange", "didSave", "didChange", "hover"];
    assert_eq!(wait_for(6), [&changes[..], &["didChange"]].concat());
    assert!(matches!(saved(), Ok(document::Saved::Written(_))));
    assert_eq!(test.on_disk().unwrap(), "/fn main() {}\n");
    drop(asked);
    test.capture.expect_errors(&[]);
}

/// The log is what a user sends when something is wrong, so it has only what kind of a message it was.
#[gpui_kit::test]
fn the_log_has_the_messages_without_what_is_in_them(cx: &mut TestAppContext) {
    let test = Test::plain("document-log", cx);
    let server = Server::install();
    let hover = json!({ "contents": "secret of the server" });
    server.script(
        &json!({ "hoverProvider": true }),
        &json!({ "textDocument/hover": hover, "$says": true }),
    );
    fs::write(test.cwd.join(FILE), "secret of the file\n").unwrap();
    let copy = test.copies.open(&test.cwd, FILE).unwrap().copy;
    let started = std::time::Instant::now();
    while server.told().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
    }
    let edit = DocumentEdit {
        range: 0..0,
        text: "secret of the user".to_string(),
        length_before: 19,
    };
    copy.change(vec![edit], 2).unwrap();
    let answer = copy.servers().hover(lsp::Utf16Position::default()).unwrap();
    assert!(futures::executor::block_on(answer).unwrap().is_some());

    let run = test.capture.diagnostics.run_file().to_path_buf();
    let log = fs::read_to_string(&run).unwrap();
    let secrets: Vec<_> = log.lines().filter(|it| it.contains("secret")).collect();
    assert_eq!(secrets, Vec::<&str>::new());
    for method in ["didOpen", "didChange", "hover"] {
        assert!(log.contains(&format!("textDocument/{method}")), "{method}");
    }
    let answered = log
        .lines()
        .filter(|it| it.contains("answered textDocument/hover"));
    assert_eq!(answered.count(), 1, "how long it took");
    // What it says itself stays, but for a message that is in it.
    assert!(log.contains("it has read all"));
}
