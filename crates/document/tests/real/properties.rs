//! What holds for all that a user can write.

use std::any::Any;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Mutex;

use document::{Answer, DocumentOrigin, OnDisk, Saved};
use git::LineChange;
use gpui_kit::component::input::{
    Backspace, Copy, CopyLineDown, CopyLineUp, Cut, Delete, DeleteLine,
    DeleteToBeginningOfLine, DeleteToEndOfLine, DeleteToNextWordEnd,
    DeleteToPreviousWordStart, Enter, Indent, MoveEnd, MoveLeft, MoveLineDown,
    MoveLineUp, Outdent, Paste, Redo, SelectAll, ToggleComments, Undo,
};
use gpui_kit::{App, ClipboardItem};
use lsp::{CodeDiagnostic, CopyEnded, FileDiagnostics, Severity, Utf16Position};
use proptest::prelude::*;
use proptest::sample::Index;
use proptest::test_runner::{Config, FileFailurePersistence, TestRunner};

use super::*;

/// One act of the user. The places are parts of the text, whatever its length is then.
#[derive(Clone, Debug)]
pub enum Act {
    Select(Vec<(Index, Index)>),
    Write(String),
    Paste(String),
    /// A letter in steps, and whether it was written in the end.
    Compose(Vec<String>, Option<String>),
    /// Any of the actions below.
    Run(Index),
    /// As a formatter or a rename does.
    Replace(Vec<(Index, Index, String)>),
    ReplaceAll(String),
}

impl Act {
    pub fn moves_lines(&self) -> bool {
        self.runs(|it| it.is::<MoveLineUp>() || it.is::<MoveLineDown>())
    }

    /// Whether it writes what was copied before.
    fn pastes(&self) -> bool {
        self.runs(<dyn Any>::is::<Paste>)
    }

    fn runs(&self, is_it: impl Fn(&dyn Any) -> bool) -> bool {
        let Self::Run(which) = self else {
            return false;
        };
        let actions = actions();
        is_it(actions[which.index(actions.len())].as_any())
    }
}

/// Pieces that are easy to cut in a wrong place.
pub fn text(most: usize) -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        8 => "[a-z ]{1,6}",
        3 => Just("\n".to_string()),
        2 => Just("\r\n".to_string()),
        1 => Just("\r".to_string()),
        1 => Just("\n\n\n".to_string()),
        2 => Just("é".to_string()),
        2 => Just("e\u{301}".to_string()),
        2 => Just("😀".to_string()),
        1 => Just("👩‍👩‍👧".to_string()),
        1 => Just("\t".to_string()),
        1 => Just("\u{2028}".to_string()),
        2 => "[(){}\"'/]",
    ];
    prop::collection::vec(piece, 0..most).prop_map(|pieces| pieces.concat())
}

pub fn act() -> impl Strategy<Value = Act> {
    let place = || (any::<Index>(), any::<Index>());
    prop_oneof![
        4 => prop::collection::vec(place(), 1..5).prop_map(Act::Select),
        6 => text(3).prop_map(Act::Write),
        2 => text(30).prop_map(Act::Paste),
        1 => (text(3), 500..3000usize).prop_map(|(text, times)| {
            Act::Paste(text.repeat(times / text.len().max(1)))
        }),
        2 => (
            prop::collection::vec("[´ˇ¨e]|に|にほ|", 1..4),
            prop::option::of("[éěë]|日本|")
        )
            .prop_map(|(steps, end)| Act::Compose(steps, end)),
        12 => any::<Index>().prop_map(Act::Run),
        1 => prop::collection::vec(
            (any::<Index>(), any::<Index>(), text(4)), 1..4
        )
            .prop_map(Act::Replace),
        1 => text(20).prop_map(Act::ReplaceAll),
    ]
}

fn actions() -> Vec<Box<dyn Action>> {
    vec![
        // The first are those that are most likely to go wrong together.
        Box::new(Undo),
        Box::new(Undo),
        Box::new(Undo),
        Box::new(Redo),
        Box::new(Redo),
        Box::new(Backspace),
        Box::new(Backspace),
        Box::new(Delete),
        Box::new(Enter {
            secondary: false,
            shift: false,
        }),
        Box::new(DeleteToBeginningOfLine),
        Box::new(DeleteToEndOfLine),
        Box::new(DeleteToPreviousWordStart),
        Box::new(DeleteToNextWordEnd),
        Box::new(DeleteLine),
        Box::new(Indent),
        Box::new(Outdent),
        Box::new(ToggleComments),
        Box::new(MoveLineUp),
        Box::new(MoveLineDown),
        Box::new(CopyLineUp),
        Box::new(CopyLineDown),
        Box::new(SelectAll),
        Box::new(Copy),
        Box::new(Cut),
        Box::new(Paste),
        Box::new(MoveLeft),
        Box::new(MoveEnd),
    ]
}

/// Does it in the window. An action waits for the end of what is going on, the rest is done at once.
fn act_in(open: &Open, act: Act, window: &mut Window, cx: &mut App) {
    let within = |text: &input::Rope, (a, b): (Index, Index)| {
        let place = |at: Index| text.floor_char_boundary(at.index(text.len() + 1));
        let (a, b) = (place(a), place(b));
        a.min(b)..a.max(b)
    };
    open.editor.update(cx, |editor, cx| match act {
        Act::Select(places) => {
            let text = editor.text().clone();
            let ranges = places.into_iter().map(|at| (within(&text, at), false));
            editor.set_selections(ranges.collect(), cx);
        }
        Act::Write(text) => {
            editor.replace_text_in_range(None, &text, window, cx);
        }
        Act::Paste(text) => {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            window.dispatch_action(Box::new(Paste), cx);
        }
        Act::Compose(steps, end) => {
            for step in steps {
                editor.replace_and_mark_text_in_range(None, &step, None, window, cx);
            }
            match end {
                Some(end) => editor.replace_text_in_range(None, &end, window, cx),
                // As when the caret is put elsewhere.
                None => editor.unmark_text(window, cx),
            }
        }
        Act::Run(which) => {
            let mut actions = actions();
            let action = actions.swap_remove(which.index(actions.len()));
            window.dispatch_action(action, cx);
        }
        Act::Replace(edits) => {
            let text = editor.text().clone();
            let edits = edits
                .into_iter()
                .map(|(a, b, new)| (within(&text, (a, b)), new));
            editor.replace_ranges(edits.collect::<Vec<_>>(), window, cx);
        }
        Act::ReplaceAll(text) => editor.replace_all(text, window, cx),
    });
}

impl Test {
    /// With a language that has comments and brackets and is quick to load.
    pub fn plain(name: &str, cx: &mut TestAppContext) -> Self {
        Self {
            language: "toml",
            ..Self::new(name, cx)
        }
    }

    /// Does all of it before the window is drawn again and the document hears of it.
    pub fn act(&self, open: &Open, acts: &[Act], cx: &mut TestAppContext) {
        // The kit falls over a move with a caret inside of a `\r\n`, and over an edit after it. The
        // document takes the caret away from there once it hears of it, which is before the next key.
        let alone = |a: &Act, b: &Act| !a.moves_lines() && !b.moves_lines();
        let mut was_move = false;
        for acts in acts.chunk_by(alone) {
            let is_move = acts[0].moves_lines();
            if is_move || was_move {
                cx.run_until_parked();
            }
            was_move = is_move;
            self.act_at_once(open, acts, cx);
        }
        cx.run_until_parked();
    }

    /// Does it and does not wait for what comes of it.
    pub fn act_at_once(&self, open: &Open, acts: &[Act], cx: &mut TestAppContext) {
        cx.update_window(self.window.get(), |_, window, cx| {
            for act in acts {
                act_in(open, act.clone(), window, cx);
            }
        })
        .unwrap();
    }
}

/// A case opens a file, runs an editor and waits for a thread, which costs a hundred times more than
/// one of a pure function. So there are fewer of them than of the others, wherever these run.
const FEWER: u32 = 20;

/// Runs `check` for many inputs in one window: a new one for each would take most of the time.
pub fn for_all<S: Strategy>(
    input: S,
    cx: &mut TestAppContext,
    check: impl Fn(S::Value, &mut TestAppContext),
) {
    let config = Config::default();
    let config = Config {
        cases: config.cases.div_ceil(FEWER),
        // Next to this file, which the usual way does not find for a test like this.
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/real/properties.proptest-regressions"
            ),
        ))),
        source_file: Some(file!()),
        ..config
    };
    let cx = RefCell::new(cx);
    let result = TestRunner::new(config).run(&input, |input| {
        let cx = &mut cx.borrow_mut();
        // What the case before has copied would make this one depend on it.
        cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
        check(input, cx);
        Ok(())
    });
    if let Err(error) = result {
        panic!("{error}");
    }
}

#[gpui_kit::test]
fn the_copy_has_the_text_of_the_editor(cx: &mut TestAppContext) {
    let test = Test::plain("document-same", cx);
    let acts = prop::collection::vec(act(), 1..12);
    let input = (text(40), prop::collection::vec(acts, 1..6));
    for_all(input, cx, |(text, acts), cx| {
        let open = test.open(&text, cx);
        for act in acts {
            test.act(&open, &act, cx);
        }
        test.assert_same(&open, cx);
        assert_eq!(test.hear(&open, cx), 0, "it had to be sent again");
    });
    test.capture.expect_errors(&[]);
}

/// What becomes of one change on its way.
#[derive(Clone, Copy, Debug)]
pub enum Fate {
    Comes,
    IsLost,
    ComesTwice,
    /// The thread of the file is gone.
    FindsNobody,
}

pub struct BadWay {
    pub copy: Box<dyn DocumentCopy>,
    /// Of the next changes. Those after them come.
    pub fates: Arc<Mutex<VecDeque<Fate>>>,
}

impl DocumentCopy for BadWay {
    fn change(
        &self,
        edits: Vec<DocumentEdit>,
        revision: u64,
    ) -> Result<(), CopyEnded> {
        let fate = self.fates.lock().unwrap().pop_front();
        match fate.unwrap_or(Fate::Comes) {
            Fate::Comes => self.copy.change(edits, revision),
            Fate::IsLost => Ok(()),
            Fate::ComesTwice => {
                self.copy.change(edits.clone(), revision)?;
                self.copy.change(edits, revision)
            }
            Fate::FindsNobody => Err(CopyEnded),
        }
    }

    fn replace(&self, text: String, revision: u64) -> Result<(), CopyEnded> {
        self.copy.replace(text, revision)
    }

    fn comes_from(&self, origin: &DocumentOrigin) -> Result<(), CopyEnded> {
        self.copy.comes_from(origin)
    }

    fn took_disk_text(&self) -> Result<(), CopyEnded> {
        self.copy.took_disk_text()
    }

    fn save(&self, revision: u64) -> Result<Answer<Saved>, CopyEnded> {
        self.copy.save(revision)
    }

    fn read_disk(&self) -> Result<Answer<OnDisk>, CopyEnded> {
        self.copy.read_disk()
    }

    fn changes(&self) -> Result<Answer<Option<Vec<LineChange>>>, CopyEnded> {
        self.copy.changes()
    }

    fn servers(&self) -> &dyn lsp::LanguageServers {
        self.copy.servers()
    }
}

#[gpui_kit::test]
fn a_lost_or_repeated_change_is_found_and_healed(cx: &mut TestAppContext) {
    let test = Test::plain("document-healed", cx);
    let fate = prop_oneof![
        3 => Just(Fate::Comes),
        1 => Just(Fate::IsLost),
        1 => Just(Fate::ComesTwice),
    ];
    let input = (
        text(10),
        prop::collection::vec(prop::collection::vec(act(), 1..4), 1..6),
        prop::collection::vec(fate, 1..15),
    );
    for_all(input, cx, |(text, acts, fates), cx| {
        let fates = Arc::new(Mutex::new(fates.into()));
        let open =
            test.open_through(&text, |copy| Box::new(BadWay { copy, fates }), cx);
        for act in acts {
            test.act(&open, &act, cx);
            test.hear(&open, cx);
        }
        // The loss of the last change is found by the next one, and the word of it needs a while.
        let started = std::time::Instant::now();
        loop {
            test.write(&open, "x", cx);
            let copy = test.copy();
            let revision = cx.update(|cx| open.document.read(cx).revision());
            let out_of_step = test.hear(&open, cx);
            if copy.revision == revision && out_of_step == 0 {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(1));
        }
        test.assert_same(&open, cx);
    });
    test.capture.expect_errors(&[]);
}

const MARKED: &str = "«m😀rk»";

/// The place of [`MARKED`] in bytes, if it is there just once.
fn marked(text: &str) -> Option<Range<usize>> {
    let mut found = text.match_indices(MARKED);
    let (start, _) = found.next()?;
    found
        .next()
        .is_none()
        .then_some(start..start + MARKED.len())
}

/// Whether a part of [`MARKED`] was copied. Once it is pasted, nobody can tell the text that the diagnostic
/// is about from its copy.
fn is_copied(cx: &mut TestAppContext) -> bool {
    let copied = cx.update(|cx| cx.read_from_clipboard()?.text());
    copied.is_some_and(|it| it.contains(['«', '»']))
}

/// The same place as a language server would say it.
fn told(text: &str, place: Range<usize>, revision: u64) -> FileDiagnostics {
    let position = |offset: usize| {
        let before = &text[..offset];
        let line = before.rsplit('\n').next().unwrap();
        Utf16Position {
            line: u32::try_from(before.matches('\n').count()).unwrap(),
            column: u32::try_from(line.encode_utf16().count()).unwrap(),
        }
    };
    let diagnostic = CodeDiagnostic {
        range: position(place.start)..position(place.end),
        severity: Severity::Error,
        code: None,
        source: None,
        message: "here".into(),
        item: serde_json::Value::Null,
    };
    FileDiagnostics {
        cwd: PathBuf::new(),
        path: FILE.into(),
        server: 1,
        revision: Some(revision),
        items: Arc::new([diagnostic]),
    }
}

/// A server speaks of a text that the user has changed since, and he goes on changing it.
#[gpui_kit::test]
fn a_diagnostic_stays_at_its_text(cx: &mut TestAppContext) {
    let test = Test::plain("document-marked", cx);
    let input = (
        (text(10), text(10)),
        prop::collection::vec(act(), 1..20),
        (any::<Index>(), any::<Index>()),
    );
    for_all(input, cx, |((before, after), acts, (seen, comes)), cx| {
        let open = test.open(&format!("{before}{MARKED}{after}"), cx);
        let comes = comes.index(acts.len());
        let seen = seen.index(comes + 1);
        let mut diagnostics = None;
        for (step, act) in acts.into_iter().enumerate() {
            let (content, revision) = cx.update(|cx| {
                let document = open.document.read(cx);
                (document.text(), document.revision())
            });
            // From here on the text is another one.
            let Some(place) = marked(&content) else {
                return;
            };
            if step == seen {
                diagnostics = Some(told(&content, place, revision));
            }
            if step == comes {
                let diagnostics = diagnostics.take().unwrap();
                open.document.update(cx, |document, cx| {
                    document.take_diagnostics(&diagnostics, cx);
                });
            }
            if act.pastes() && is_copied(cx) {
                return;
            }
            // A line that is moved is written anew.
            if !act.moves_lines() {
                test.act(&open, &[act], cx);
            }
        }
        let (content, shown) = cx.update(|cx| {
            let editor = open.editor.read(cx);
            let shown = editor.diagnostics().unwrap().iter();
            let shown = shown.map(|it| it.range.clone()).collect::<Vec<_>>();
            (editor.text().to_string(), shown)
        });
        if let Some(place) = marked(&content) {
            assert_eq!(shown, [place], "in {content:?}");
        }
    });
    test.capture.expect_errors(&[]);
}
