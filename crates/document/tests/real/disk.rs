//! The text and the file on the disk: saves, and what other programs do to the file.

#[path = "disk/properties.rs"]
mod properties;

use std::os::unix::fs::PermissionsExt as _;
use std::sync::Mutex;

use document::{DocumentState, LineEnding, NotSaved, Trouble};
use gpui_kit::component::input::{Enter, MoveLineDown, Paste};
use gpui_kit::{ClipboardItem, point, px};

use super::properties::{BadWay, Fate};
use super::*;

type Ended = std::result::Result<(), NotSaved>;

impl Test {
    fn file(&self) -> PathBuf {
        self.cwd.join(FILE)
    }

    pub(crate) fn on_disk(&self) -> Option<String> {
        fs::read_to_string(self.file()).ok()
    }

    fn state(open: &Open, cx: &TestAppContext) -> DocumentState {
        cx.read(|cx| open.document.read(cx).state().clone())
    }

    fn is_unsaved(open: &Open, cx: &TestAppContext) -> bool {
        Self::state(open, cx).is_unsaved
    }

    fn trouble(open: &Open, cx: &TestAppContext) -> Option<Trouble> {
        Self::state(open, cx).trouble
    }

    /// Asks for a save and does not wait for its end.
    fn begin_save(
        open: &Open,
        cx: &mut TestAppContext,
    ) -> impl FnMut() -> Option<Ended> + use<> {
        let mut end = open.document.update(cx, document::Document::save);
        move || end.try_recv().unwrap()
    }

    fn save(open: &Open, cx: &mut TestAppContext) -> Ended {
        let mut end = Self::begin_save(open, cx);
        cx.run_until_parked();
        end().expect("the save has ended")
    }

    /// Another program has written the file, and the document hears of it.
    fn outside(&self, open: &Open, text: &str, cx: &mut TestAppContext) {
        fs::write(self.file(), text).unwrap();
        Self::look(open, cx);
    }

    /// What the news of a change lead to.
    fn look(open: &Open, cx: &mut TestAppContext) {
        open.document.update(cx, document::Document::read_disk);
        cx.run_until_parked();
    }

    fn carets(open: &Open, cx: &TestAppContext) -> Vec<Range<usize>> {
        let selections = cx.read(|cx| open.editor.read(cx).selections());
        selections.into_iter().map(|(range, _)| range).collect()
    }
}

#[gpui_kit::test]
fn a_save_writes_the_text_and_what_comes_meanwhile_is_unsaved(
    cx: &mut TestAppContext,
) {
    let test = Test::plain("disk-save", cx);
    let open = test.open("one\n", cx);
    assert_eq!(Test::state(&open, cx), DocumentState::default());
    test.write(&open, "a", cx);
    let state = Test::state(&open, cx);
    assert!(state.is_unsaved && state.is_only_here && state.can_save());
    assert_eq!(Test::save(&open, cx), Ok(()));
    assert_eq!(test.on_disk().unwrap(), "aone\n");
    assert_eq!(Test::state(&open, cx), DocumentState::default());

    // Written before the answer comes.
    test.write(&open, "b", cx);
    let mut end = Test::begin_save(&open, cx);
    assert!(Test::state(&open, cx).is_saving);
    test.write(&open, "c", cx);
    cx.run_until_parked();
    assert_eq!(end(), Some(Ok(())));
    assert_eq!(test.on_disk().unwrap(), "abone\n");
    assert_eq!(Test::text(&open, cx), "abcone\n");
    assert!(Test::is_unsaved(&open, cx));

    // Two at once: the second writes what the first did not have.
    let mut first = Test::begin_save(&open, cx);
    test.write(&open, "d", cx);
    let mut second = Test::begin_save(&open, cx);
    cx.run_until_parked();
    assert_eq!((first(), second()), (Some(Ok(())), Some(Ok(()))));
    assert_eq!(test.on_disk().unwrap(), "abcdone\n");
    assert!(!Test::is_unsaved(&open, cx));
    test.assert_same(&open, cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn an_undo_of_all_edits_makes_it_clean(cx: &mut TestAppContext) {
    let test = Test::plain("disk-undo", cx);
    let open = test.open("one\n", cx);
    test.write(&open, "a", cx);
    test.run(Backspace, cx);
    assert!(!Test::is_unsaved(&open, cx));
    test.write(&open, "b", cx);
    Test::save(&open, cx).unwrap();
    // What is on the disk now is the text with the letter.
    for _ in 0..4 {
        test.run(Undo, cx);
    }
    assert_eq!(Test::text(&open, cx), "one\n");
    assert!(Test::is_unsaved(&open, cx));
    for _ in 0..4 {
        test.run(Redo, cx);
    }
    assert!(!Test::is_unsaved(&open, cx));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_change_on_the_disk_is_taken_by_a_clean_text_as_an_edit(
    cx: &mut TestAppContext,
) {
    let test = Test::plain("disk-reload", cx);
    let lines = |range: Range<usize>| -> String {
        range
            .map(|number| format!("n{number} = 1\n"))
            .collect::<Vec<_>>()
            .concat()
    };
    let before = lines(0..500);
    let open = test.open(&before, cx);
    let place = before.find("n250 ").unwrap();
    test.select(&open, vec![place..place + 4], cx);
    test.draw(cx);
    let top = |cx: &TestAppContext| {
        cx.read(|cx| {
            let editor = open.editor.read(cx);
            let rows = editor.visible_row_range().unwrap();
            let content = editor.text().to_string();
            content.lines().nth(rows.start).unwrap().to_string()
        })
    };
    let seen = top(cx);
    assert_ne!(seen, "n0 = 1", "it has scrolled to the caret");

    // Two lines more at the top, one at the end is gone.
    let after = format!("# a\n# b\n{}", lines(0..499));
    test.outside(&open, &after, cx);
    test.draw(cx);
    assert_eq!(Test::text(&open, cx), after);
    assert_eq!(Test::state(&open, cx), DocumentState::default());
    let moved = place + "# a\n# b\n".len();
    assert_eq!(Test::carets(&open, cx), [moved..moved + 4]);
    assert_eq!(top(cx), seen, "the same lines are in sight");
    test.assert_same(&open, cx);

    // The history is there: the undo brings the old text, which is not on the disk any more.
    test.run(Undo, cx);
    assert_eq!(Test::text(&open, cx), before);
    assert!(Test::is_unsaved(&open, cx));
    test.run(Redo, cx);
    assert!(!Test::is_unsaved(&open, cx));
    // The redo leaves one caret, not one at each edit.
    assert_eq!(Test::carets(&open, cx).len(), 1);
    // A save knows that the text comes from the new file.
    test.write(&open, "x", cx);
    assert_eq!(Test::save(&open, cx), Ok(()));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn an_unsaved_text_and_a_new_file_wait_for_the_user(cx: &mut TestAppContext) {
    let test = Test::plain("disk-conflict", cx);
    let open = test.open("one\n", cx);
    let answer = |act: fn(&mut Document, &mut Context<Document>),
                  cx: &mut TestAppContext| {
        open.document.update(cx, act);
        cx.run_until_parked();
    };
    test.write(&open, "a", cx);
    test.outside(&open, "theirs\n", cx);
    assert_eq!(Test::trouble(&open, cx), Some(Trouble::Changed));
    assert_eq!(Test::text(&open, cx), "aone\n");
    assert_eq!(Test::save(&open, cx), Err(NotSaved::Refused));
    assert_eq!(test.on_disk().unwrap(), "theirs\n");

    // The one of the disk. An undo has the other one still.
    answer(Document::take_disk, cx);
    assert_eq!(Test::text(&open, cx), "theirs\n");
    assert_eq!(Test::state(&open, cx), DocumentState::default());
    test.run(Undo, cx);
    assert_eq!(Test::text(&open, cx), "aone\n");

    // Mine. It is for what the user knows of, not for what comes after.
    test.outside(&open, "theirs again\n", cx);
    answer(Document::keep_mine, cx);
    let state = Test::state(&open, cx);
    assert_eq!((state.trouble, state.is_unsaved), (None, true));
    fs::write(test.file(), "newer\n").unwrap();
    // The event is not here yet, the save finds it by itself.
    assert_eq!(Test::save(&open, cx), Err(NotSaved::Refused));
    assert_eq!(Test::trouble(&open, cx), Some(Trouble::Changed));
    assert_eq!(test.on_disk().unwrap(), "newer\n");
    answer(Document::keep_mine, cx);
    assert_eq!(Test::save(&open, cx), Ok(()));
    assert_eq!(test.on_disk().unwrap(), "aone\n");

    // The file is as it was again, there and back like a branch.
    test.write(&open, "b", cx);
    test.outside(&open, "another branch\n", cx);
    assert_eq!(Test::trouble(&open, cx), Some(Trouble::Changed));
    test.outside(&open, "aone\n", cx);
    assert_eq!(Test::trouble(&open, cx), None);
    assert!(Test::is_unsaved(&open, cx));
    // Another program has written the same as the user.
    let mine = Test::text(&open, cx);
    test.outside(&open, &mine, cx);
    assert_eq!(Test::state(&open, cx), DocumentState::default());
    test.capture.expect_errors(&[]);
}

/// Text written after the answer was not given up.
#[gpui_kit::test]
fn what_is_written_after_the_answer_stays(cx: &mut TestAppContext) {
    let test = Test::plain("disk-answer", cx);
    let open = test.open("one\n", cx);
    test.write(&open, "a", cx);
    test.outside(&open, "theirs\n", cx);
    open.document.update(cx, Document::take_disk);
    test.write(&open, "b", cx);
    cx.run_until_parked();
    assert_eq!(Test::text(&open, cx), "abone\n");
    assert_eq!(Test::trouble(&open, cx), Some(Trouble::Changed));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_file_that_is_gone_can_be_saved_again_and_comes_back(cx: &mut TestAppContext) {
    let test = Test::plain("disk-gone", cx);
    let open = test.open("one\n", cx);
    fs::remove_file(test.file()).unwrap();
    Test::look(&open, cx);
    let state = Test::state(&open, cx);
    assert_eq!(state.trouble, Some(Trouble::Gone));
    assert!(!state.is_unsaved && state.is_only_here && state.can_save());
    // As git does it: the file is there again, with the same text and with another one.
    test.outside(&open, "one\n", cx);
    assert_eq!(Test::state(&open, cx), DocumentState::default());
    fs::remove_file(test.file()).unwrap();
    Test::look(&open, cx);
    test.outside(&open, "two\n", cx);
    assert_eq!(Test::text(&open, cx), "two\n");
    assert_eq!(Test::state(&open, cx), DocumentState::default());

    // As editors save: the new file is renamed over the old one.
    let beside = test.cwd.join("a.rs.tmp");
    fs::write(&beside, "three\n").unwrap();
    fs::rename(&beside, test.file()).unwrap();
    Test::look(&open, cx);
    assert_eq!(Test::text(&open, cx), "three\n");

    test.write(&open, "a", cx);
    fs::remove_file(test.file()).unwrap();
    Test::look(&open, cx);
    assert!(Test::is_unsaved(&open, cx));
    assert_eq!(Test::save(&open, cx), Ok(()));
    assert_eq!(test.on_disk().unwrap(), "athree\n");
    assert_eq!(Test::state(&open, cx), DocumentState::default());
    test.capture.expect_errors(&[]);
}

/// There is nothing in it that could be lost, so nobody is asked when it is closed.
#[gpui_kit::test]
fn an_empty_file_that_is_gone_has_nothing_to_save(cx: &mut TestAppContext) {
    let test = Test::plain("disk-gone-empty", cx);
    let open = test.open("", cx);
    fs::remove_file(test.file()).unwrap();
    Test::look(&open, cx);
    let state = Test::state(&open, cx);
    assert_eq!(state.trouble, Some(Trouble::Gone));
    assert!(!state.is_only_here && !state.is_unsaved);
    test.write(&open, "a", cx);
    assert!(Test::state(&open, cx).is_only_here);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn the_folder_of_the_file_is_made_again(cx: &mut TestAppContext) {
    let test = Test::plain("disk-folder", cx);
    let open = test.open("one\n", cx);
    test.write(&open, "a", cx);
    fs::remove_dir_all(&test.cwd).unwrap();
    Test::look(&open, cx);
    assert_eq!(Test::trouble(&open, cx), Some(Trouble::Gone));
    assert_eq!(Test::save(&open, cx), Ok(()));
    assert_eq!(test.on_disk().unwrap(), "aone\n");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_file_that_became_no_text_is_not_shown_and_not_written_over(
    cx: &mut TestAppContext,
) {
    let test = Test::plain("disk-binary", cx);
    let open = test.open("one\n", cx);
    fs::write(test.file(), [0xff, 0x00]).unwrap();
    Test::look(&open, cx);
    let reason = "it is not a text file".to_string();
    assert_eq!(Test::trouble(&open, cx), Some(Trouble::Unreadable(reason)));
    assert_eq!(Test::text(&open, cx), "one\n");
    assert_eq!(Test::save(&open, cx), Err(NotSaved::Refused));
    assert_eq!(fs::read(test.file()).unwrap(), [0xff, 0x00]);
    open.document.update(cx, Document::keep_mine);
    assert_eq!(Test::save(&open, cx), Ok(()));
    assert_eq!(test.on_disk().unwrap(), "one\n");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_file_without_the_right_to_write_says_so(cx: &mut TestAppContext) {
    let test = Test::plain("disk-rights", cx);
    let allow = |mode| {
        let rights = fs::Permissions::from_mode(mode);
        fs::set_permissions(test.file(), rights).unwrap();
    };
    let open = test.open("one\n", cx);
    test.write(&open, "a", cx);
    // The right was taken since.
    allow(0o444);
    let Err(NotSaved::Failed(error)) = Test::save(&open, cx) else {
        panic!("it cannot be saved");
    };
    assert!(matches!(error, Error::Failed { .. }));
    assert!(error.to_string().contains("Permission denied"), "{error}");
    assert_eq!(test.on_disk().unwrap(), "one\n");
    let state = Test::state(&open, cx);
    // The user can go on, and save once the right is back.
    assert!(state.is_unsaved && !state.is_read_only && state.trouble.is_none());
    allow(0o644);
    assert_eq!(Test::save(&open, cx), Ok(()));

    allow(0o444);
    let opened = test.copies.open(&test.cwd, FILE).unwrap();
    assert!(opened.is_read_only);
    drop(opened);
    allow(0o644);
    test.capture.expect_errors(&["a document was not saved"]);
}

#[gpui_kit::test]
fn a_save_goes_on_after_the_servers_have_ended(cx: &mut TestAppContext) {
    let test = Test::plain("disk-ended", cx);
    let open = test.open("one\n", cx);
    test.write(&open, "a", cx);
    test.folders.close(&test.cwd);
    assert_eq!(Test::save(&open, cx), Ok(()));
    assert_eq!(test.on_disk().unwrap(), "aone\n");
    // It knows what the text comes from all the same.
    fs::write(test.file(), "theirs\n").unwrap();
    test.folders.close(&test.cwd);
    test.write(&open, "b", cx);
    assert_eq!(Test::save(&open, cx), Err(NotSaved::Refused));
    assert_eq!(test.on_disk().unwrap(), "theirs\n");
    assert_eq!(Test::trouble(&open, cx), Some(Trouble::Changed));

    // A folder that is gone has no servers, and the save makes it again.
    fs::remove_dir_all(&test.cwd).unwrap();
    test.folders.close(&test.cwd);
    test.write(&open, "c", cx);
    assert_eq!(Test::save(&open, cx), Ok(()));
    assert_eq!(test.on_disk().unwrap(), "abcone\n");
    assert!(!Test::state(&open, cx).is_only_here);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_save_finds_that_the_last_change_was_lost(cx: &mut TestAppContext) {
    let test = Test::plain("disk-lost", cx);
    let fates = Arc::new(Mutex::new([Fate::Comes, Fate::IsLost].into()));
    let way = |copy| -> Box<dyn DocumentCopy> { Box::new(BadWay { copy, fates }) };
    let open = test.open_through("one\n", way, cx);
    test.write(&open, "a", cx);
    test.write(&open, "b", cx);
    assert_eq!(Test::save(&open, cx), Ok(()));
    assert_eq!(test.on_disk().unwrap(), "abone\n");
    test.assert_same(&open, cx);
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_document_whose_copy_has_ended_gets_another_one(cx: &mut TestAppContext) {
    let test = Test::plain("disk-ended", cx);
    let fates = Arc::new(Mutex::new([Fate::FindsNobody].into()));
    let way = |copy| -> Box<dyn DocumentCopy> { Box::new(BadWay { copy, fates }) };
    let open = test.open_through("one\n", way, cx);
    // The second letter comes while the file is opened again.
    test.edit(&open, cx, |editor, window, cx| {
        editor.replace_text_in_range(None, "a", window, cx);
        editor.replace_text_in_range(None, "b", window, cx);
    });
    cx.run_until_parked();
    test.assert_same(&open, cx);
    test.write(&open, "c", cx);
    test.assert_same(&open, cx);
    assert_eq!(Test::save(&open, cx), Ok(()));
    assert_eq!(test.on_disk().unwrap(), "abcone\n");
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn line_breaks_are_put_right_by_a_save(cx: &mut TestAppContext) {
    let test = Test::plain("disk-crlf", cx);
    let open = test.open("a\r\nb\r\n", cx);
    test.caret(&open, 1, cx);
    let enter = || Enter {
        secondary: false,
        shift: false,
    };
    test.run(enter(), cx);
    cx.write_to_clipboard(ClipboardItem::new_string("x\ny".into()));
    test.run(Paste, cx);
    assert_eq!(Test::save(&open, cx), Ok(()));
    assert_eq!(test.on_disk().unwrap(), "a\r\nx\r\ny\r\nb\r\n");
    assert_eq!(Test::text(&open, cx), test.on_disk().unwrap());
    assert!(!Test::is_unsaved(&open, cx));
    test.assert_same(&open, cx);
    // The caret is still after the `y`.
    assert_eq!(Test::carets(&open, cx), [7..7]);

    // What was pasted into a file of the other kind takes its breaks too.
    let open = test.open("a\nb\n", cx);
    test.caret(&open, 1, cx);
    cx.write_to_clipboard(ClipboardItem::new_string("x\r\ny".into()));
    test.run(Paste, cx);
    assert_eq!(Test::save(&open, cx), Ok(()));
    assert_eq!(test.on_disk().unwrap(), "ax\ny\nb\n");

    // A file that had both keeps both.
    let open = test.open("a\r\nb\n", cx);
    test.caret(&open, 1, cx);
    test.run(enter(), cx);
    assert_eq!(Test::save(&open, cx), Ok(()));
    assert_eq!(test.on_disk().unwrap(), "a\n\r\nb\n");
    test.capture.expect_errors(&[]);
}

/// The user can choose the other kind. Who takes it back by an undo has the text as it was, but the
/// file is still to end its lines so.
#[gpui_kit::test]
fn a_chosen_line_ending_is_one_step_to_undo(cx: &mut TestAppContext) {
    let test = Test::plain("disk-ending", cx);
    let open = test.open("a\r\nb\nc", cx);
    let ending =
        |cx: &TestAppContext| cx.read(|cx| open.document.read(cx).line_ending());
    assert_eq!(ending(cx), LineEnding::Mixed);
    for (chosen, text) in [
        (LineEnding::Crlf, "a\r\nb\r\nc"),
        (LineEnding::Lf, "a\nb\nc"),
    ] {
        open.document
            .update(cx, |it, cx| it.set_line_ending(chosen, cx));
        cx.run_until_parked();
        assert_eq!((ending(cx), &*Test::text(&open, cx)), (chosen, text));
        assert!(Test::is_unsaved(&open, cx));
        test.assert_same(&open, cx);
        test.run(Undo, cx);
        assert_eq!(Test::text(&open, cx), "a\r\nb\nc");
        assert_eq!(ending(cx), chosen);
    }
    test.write(&open, "x", cx);
    assert_eq!(Test::save(&open, cx), Ok(()));
    assert!(!test.on_disk().unwrap().contains('\r'));
    test.capture.expect_errors(&[]);
}

/// What is seen is what is saved.
#[gpui_kit::test]
fn a_save_takes_a_letter_that_is_being_composed(cx: &mut TestAppContext) {
    let test = Test::plain("disk-composed", cx);
    let open = test.open("ab", cx);
    test.caret(&open, 1, cx);
    let compose = |text: &str, cx: &mut TestAppContext| {
        test.edit(&open, cx, |editor, window, cx| {
            editor.replace_and_mark_text_in_range(None, text, None, window, cx);
        });
    };
    compose("´", cx);
    assert!(
        Test::is_unsaved(&open, cx),
        "it would be lost with the editor"
    );
    assert_eq!(Test::save(&open, cx), Ok(()));
    assert_eq!(test.on_disk().unwrap(), "a´b");
    assert!(!Test::is_unsaved(&open, cx));

    // One that is given up leaves nothing to save.
    compose("ˇ", cx);
    assert!(Test::is_unsaved(&open, cx));
    // The file must not change under the composing.
    test.outside(&open, "theirs", cx);
    assert_eq!(Test::trouble(&open, cx), Some(Trouble::Changed));
    compose("", cx);
    test.edit(&open, cx, |editor, window, cx| {
        editor.unmark_text(window, cx);
    });
    cx.run_until_parked();
    let state = Test::state(&open, cx);
    assert!(!state.is_unsaved && state.trouble == Some(Trouble::Changed));
    test.assert_same(&open, cx);
    test.capture.expect_errors(&[]);
}

/// What is written between the two would tear them apart.
#[gpui_kit::test]
fn a_caret_does_not_stay_inside_of_a_break_that_was_just_made(
    cx: &mut TestAppContext,
) {
    let test = Test::plain("disk-break", cx);
    let open = test.open("a\nb\n", cx);
    test.caret(&open, 1, cx);
    test.write(&open, "\r", cx);
    assert_eq!(Test::text(&open, cx), "a\r\nb\n");
    assert_eq!(Test::carets(&open, cx), [1..1]);
    test.write(&open, "y", cx);
    assert_eq!(Test::text(&open, cx), "ay\r\nb\n");
    test.assert_same(&open, cx);
    test.capture.expect_errors(&[]);
}

/// The kit 1.2.0 puts the caret past the end of the text, where the next letter is a panic.
#[gpui_kit::test]
fn a_line_moves_down_with_a_caret_inside_of_its_break(cx: &mut TestAppContext) {
    let test = Test::plain("disk-caret", cx);
    let open = test.open("a\n\nb", cx);
    // A `\r` that is written right before a `\n`.
    test.caret(&open, 1, cx);
    test.write(&open, "\r", cx);
    test.run(MoveLineDown, cx);
    test.write(&open, "x", cx);
    // And a caret that is put there.
    let content = Test::text(&open, cx);
    let inside = content.find("\r\n").unwrap() + 1;
    test.caret(&open, inside, cx);
    assert_eq!(Test::carets(&open, cx), [inside - 1..inside - 1]);
    for _ in 0..4 {
        test.run(MoveLineDown, cx);
        test.write(&open, "y", cx);
    }
    test.assert_same(&open, cx);
    test.capture.expect_errors(&[]);
}

/// The whole way: the system tells the copies, the copies the document.
#[gpui_kit::test]
fn the_document_hears_of_a_change_on_the_disk(cx: &mut TestAppContext) {
    let test = Test::plain("disk-heard", cx);
    let open = test.open("one\n", cx);
    // Our own save is no news.
    test.write(&open, "a", cx);
    Test::save(&open, cx).unwrap();
    fs::write(test.file(), "theirs\n").unwrap();
    let started = std::time::Instant::now();
    while Test::text(&open, cx) != "theirs\n" {
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(10));
        test.hear(&open, cx);
    }
    fs::remove_file(test.file()).unwrap();
    while Test::trouble(&open, cx) != Some(Trouble::Gone) {
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(10));
        test.hear(&open, cx);
    }
    test.capture.expect_errors(&[]);
}

/// A file as large as the editor takes, asked at each key whether it is unsaved.
#[gpui_kit::test]
#[ignore = "it is a measurement: cargo nextest run --run-ignored only -E 'test(large_file)' --no-capture"]
fn a_large_file_is_compared_quickly(cx: &mut TestAppContext) {
    let test = Test::plain("disk-large", cx);
    let content = "value = 1\n".repeat(1_600_000);
    let open = test.open(&content, cx);
    test.caret(&open, content.len() / 2, cx);
    test.write(&open, "abc", cx);
    // As long as the one on the disk, so the lengths do not say it.
    test.edit(&open, cx, |editor, _, cx| {
        let end = editor.text().len();
        editor.set_selected_range(end - 3..end, cx);
    });
    let started = std::time::Instant::now();
    test.write(&open, "", cx);
    println!("one edit of 16 MB: {:?}", started.elapsed());
    assert!(Test::is_unsaved(&open, cx));
    test.capture.expect_errors(&[]);
}

#[gpui_kit::test]
fn a_scrolled_editor_stays_where_it_is_when_nothing_moves(cx: &mut TestAppContext) {
    let test = Test::plain("disk-scroll", cx);
    let content = "value = 1\n".repeat(300);
    let open = test.open(&content, cx);
    // The caret is at the top, out of sight.
    test.edit(&open, cx, |editor, _, cx| {
        editor.set_scroll_offset(point(px(0.), px(-2_000.)), cx);
    });
    test.draw(cx);
    let offset =
        |cx: &TestAppContext| cx.read(|cx| open.editor.read(cx).scroll_offset());
    let before = offset(cx);
    test.outside(&open, &format!("{content}last = 2\n"), cx);
    test.draw(cx);
    assert_eq!(offset(cx), before);
    test.capture.expect_errors(&[]);
}

/// The lines in sight stay in sight, however many come or go above them.
#[gpui_kit::test]
fn a_change_above_what_is_in_sight_does_not_move_it(cx: &mut TestAppContext) {
    let test = Test::plain("disk-scroll-above", cx);
    let lines: Vec<_> = (0..300).map(|it| format!("v{it} = 1\n")).collect();
    let open = test.open(&lines.concat(), cx);
    test.edit(&open, cx, |editor, _, cx| {
        editor.set_scroll_offset(point(px(0.), px(-2_000.)), cx);
    });
    test.draw(cx);
    let sight = |cx: &TestAppContext| {
        cx.read(|cx| {
            let editor = open.editor.read(cx);
            let height = editor.line_height().unwrap();
            (editor.scroll_offset().y, height)
        })
    };
    let (before, height) = sight(cx);
    // Ten lines go and three come.
    let new = ["a = 1\n", "b = 1\n", "c = 1\n"].concat();
    test.outside(&open, &(new.clone() + &lines[10..].concat()), cx);
    test.draw(cx);
    assert_eq!(sight(cx).0, before + height * 7.);
    // Only three come.
    test.outside(&open, &(new.clone() + &new + &lines[10..].concat()), cx);
    test.draw(cx);
    assert_eq!(sight(cx).0, before + height * 4.);
    test.capture.expect_errors(&[]);
}

/// A save by itself is due some time after the last letter, and only for a text that is unsaved.
#[gpui_kit::test]
fn a_save_is_due_after_the_last_letter_of_an_unsaved_text(cx: &mut TestAppContext) {
    let test = Test::plain("disk-autosave", cx);
    let open = test.open("one\n", cx);
    assert_eq!(
        cx.read(|cx| open.document.read(cx).path().to_string()),
        FILE
    );
    let due = std::rc::Rc::new(Cell::new(0));
    let _told = cx.update(|cx| {
        let due = due.clone();
        cx.subscribe(&open.document, move |_, _: &document::SaveDue, _| {
            due.set(due.get() + 1);
        })
    });
    let delay = Duration::from_millis(500);
    let wait = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(delay * 2);
        cx.run_until_parked();
    };
    open.document
        .update(cx, |document, cx| document.set_autosave(Some(delay), cx));
    wait(cx);
    assert_eq!(due.get(), 0, "nothing is unsaved");
    test.write(&open, "x", cx);
    wait(cx);
    assert_eq!(due.get(), 1);
    test.capture.expect_errors(&[]);
}

impl Test {
    /// The same, where the folder is a repository whose last commit has the file with this text.
    fn committed(name: &str, content: &str, cx: &mut TestAppContext) -> Self {
        let mut test = Self::plain(name, cx);
        fs::write(test.file(), content).unwrap();
        let git = |args: &[&str]| {
            let mut git = Environment::inherited().command("git");
            let who = ["-c", "user.name=a", "-c", "user.email=a@b.c"];
            let status = git.current_dir(&test.cwd).args(who).args(args).status();
            assert!(status.unwrap().success(), "{args:?}");
        };
        git(&["init", "--quiet"]);
        git(&["add", "."]);
        git(&["commit", "--quiet", "--no-gpg-sign", "--message", "first"]);
        let open_files = OpenFiles::default();
        let repositories = git::LocalRepositories::new(
            Watches::new().unwrap(),
            open_files.clone(),
            Environment::inherited(),
        );
        let copies = LocalCopies::new(
            test.folders.clone(),
            Watches::new().unwrap(),
            open_files,
        )
        .with_repositories(Arc::new(repositories));
        test.copies = Arc::new(copies);
        test.events = RefCell::new(test.copies.news());
        test
    }

    /// Lets the pause after the last change pass, until the marks are these.
    fn wait_for_marks(
        &self,
        open: &Open,
        marks: &[(char, Range<usize>)],
        cx: &mut TestAppContext,
    ) {
        self.wait_for(open, cx, "marks", |cx| {
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
            cx.read(|cx| open.document.read(cx).marked_changes(cx)) == marks
        });
    }
}

/// The lines that differ from the last commit are marked, and the user goes from one to another.
#[gpui_kit::test]
fn the_lines_that_differ_from_the_last_commit_are_marked(cx: &mut TestAppContext) {
    let content = "one\ntwo\nthree\nfour\n";
    let test = Test::committed("disk-changes", content, cx);
    let open = test.open(content, cx);
    test.wait_for_marks(&open, &[], cx);
    test.caret(&open, 3, cx);
    test.write(&open, "x", cx);
    test.wait_for_marks(&open, &[('~', 0..5)], cx);
    // Another change of one line, before the first one is compared again.
    test.run(Undo, cx);
    test.caret(&open, "one\ntwo\nthree".len(), cx);
    test.write(&open, "x", cx);
    test.wait_for_marks(&open, &[('~', 8..15)], cx);
    test.caret(&open, 3, cx);
    test.write(&open, "x", cx);
    test.wait_for_marks(&open, &[('~', 0..5), ('~', 9..16)], cx);
    let near = |line, is_next, cx: &TestAppContext| {
        cx.read(|cx| open.document.read(cx).change_near(line, is_next, cx))
    };
    assert_eq!(near(1, false, cx), Some(0));
    assert_eq!(near(1, true, cx), Some(2));
    assert_eq!(near(3, true, cx), Some(0));
    assert_eq!(near(0, false, cx), Some(2));
    test.capture.expect_errors(&[]);
}
