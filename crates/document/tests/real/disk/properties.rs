//! What holds for a file that both the user and other programs change.

use proptest::prelude::*;

use super::super::properties::{Act, act, for_all, text};
use super::*;

/// One thing that happens to an open file.
#[derive(Clone, Debug)]
enum Step {
    /// The user writes.
    Edit(Vec<Act>),
    /// A save, and what the user writes before it has ended.
    Save(Vec<Act>),
    /// Another program, of which the document need not have heard yet.
    Outside(Outside),
    /// The document hears of what has happened.
    Look,
    /// The user answers, if there is something to answer. With what they write before the text of the
    /// disk is there.
    Take(Vec<Act>),
    Keep,
    /// The servers of the folder end.
    End,
}

#[derive(Clone, Debug)]
enum Outside {
    Writes(String),
    /// The text that the document comes from, as a branch there and back.
    PutsBack,
    Removes,
    /// Writes it elsewhere and renames it over the file.
    Replaces(String),
}

fn step() -> impl Strategy<Value = Step> {
    let acts = || prop::collection::vec(act(), 0..4);
    // A move of a line has to wait for the document, see `Test::act`.
    let is_plain = |act: &Act| !act.moves_lines();
    let at_once =
        || prop::collection::vec(act().prop_filter("a move", is_plain), 0..4);
    let outside = prop_oneof![
        3 => text(12).prop_map(Outside::Writes),
        2 => Just(Outside::PutsBack),
        2 => Just(Outside::Removes),
        1 => text(12).prop_map(Outside::Replaces),
    ];
    prop_oneof![
        8 => acts().prop_map(Step::Edit),
        6 => at_once().prop_map(Step::Save),
        6 => outside.prop_map(Step::Outside),
        5 => Just(Step::Look),
        2 => at_once().prop_map(Step::Take),
        3 => Just(Step::Keep),
        1 => Just(Step::End),
    ]
}

/// What the test knows of the file by itself.
struct Known {
    /// The text on the disk that a save may write over: the document comes from it, or the user has
    /// said so. `None` is no file.
    accepted: Option<String>,
    /// What the document has seen on the disk the last time it looked.
    seen: Option<String>,
    /// Whether one of the texts so far had the same line break on all its lines. Then a save can put
    /// them right.
    had_one_break: bool,
}

impl Known {
    /// What the user has just written is still there. Unless they have taken all edits back: then
    /// nothing is unsaved, and the new file is loaded.
    fn assert_kept(&self, typed: &str, now: &str, disk: Option<&str>) {
        let is_clean = self.accepted.as_deref() == Some(typed);
        let is_loaded = is_clean && disk == Some(now);
        assert!(now == typed || is_loaded, "{typed:?} is {now:?}");
    }
}

fn has_one_break(text: &str) -> bool {
    !text.contains("\r\n") || !text.replace("\r\n", "").contains('\n')
}

/// The same but for the line breaks, which a save puts right.
fn is_same_but_breaks(a: &str, b: &str) -> bool {
    a.replace('\r', "") == b.replace('\r', "")
}

/// Whatever happens, in any order: a text of the user is in the editor, on the disk, or the user has
/// given it up, and a text of another program is not written over without an answer.
#[gpui_kit::test]
#[expect(
    clippy::too_many_lines,
    reason = "it is one story from its start to its end"
)]
fn no_text_is_lost_in_silence(cx: &mut TestAppContext) {
    let test = Test::plain("disk-nothing-lost", cx);
    let input = (text(25), prop::collection::vec(step(), 1..14));
    for_all(input, cx, |(start, steps), cx| {
        let open = test.open(&start, cx);
        let mut known = Known {
            accepted: Some(start.clone()),
            had_one_break: has_one_break(&start),
            seen: Some(start),
        };
        for step in steps {
            let mine = Test::text(&open, cx);
            let disk = test.on_disk();
            let before = Test::state(&open, cx);
            match step {
                Step::Edit(acts) => {
                    test.act(&open, &acts, cx);
                    assert_eq!(test.on_disk(), disk, "an edit writes nothing");
                }
                Step::Save(acts) => {
                    let mut end = Test::begin_save(&open, cx);
                    let sent = Test::text(&open, cx);
                    if known.had_one_break {
                        assert!(is_same_but_breaks(&sent, &mine));
                    } else {
                        assert_eq!(sent, mine);
                    }
                    test.act_at_once(&open, &acts, cx);
                    let typed = Test::text(&open, cx);
                    cx.run_until_parked();
                    let content = Test::text(&open, cx);
                    known.assert_kept(&typed, &content, disk.as_deref());
                    let end = end().expect("the save has ended");
                    let now = test.on_disk();
                    let may_write = disk.is_none()
                        || disk == known.accepted
                        || disk.as_ref() == Some(&sent);
                    // Only the line breaks were other than in the text it comes from, and the save has put
                    // them right.
                    let is_back = before.trouble.is_none()
                        && known.accepted.as_ref() == Some(&sent);
                    match end {
                        // Nothing was to be saved, whatever is on the disk.
                        Ok(()) if (!before.can_save() || is_back) && now == disk => {
                        }
                        Ok(()) => {
                            assert_eq!(now.as_ref(), Some(&sent));
                            assert!(may_write, "{disk:?} was written over");
                            known.accepted = now.clone();
                            known.seen = now;
                        }
                        Err(NotSaved::Refused) => {
                            assert_eq!(now, disk);
                            assert!(!may_write, "there was no reason to refuse");
                            known.seen = now;
                        }
                        Err(error) => panic!("{error:?}"),
                    }
                }
                Step::Outside(outside) => {
                    let file = test.file();
                    match outside {
                        Outside::Writes(content) => {
                            fs::write(file, content).unwrap();
                        }
                        Outside::PutsBack => {
                            if let Some(content) = &known.accepted {
                                fs::write(file, content).unwrap();
                            }
                        }
                        Outside::Removes if disk.is_some() => {
                            fs::remove_file(file).unwrap();
                        }
                        Outside::Removes => {}
                        Outside::Replaces(content) => {
                            let beside = test.cwd.join("beside");
                            fs::write(&beside, content).unwrap();
                            fs::rename(&beside, file).unwrap();
                        }
                    }
                    assert_eq!(Test::text(&open, cx), mine);
                    continue;
                }
                Step::Look | Step::End => {
                    if matches!(step, Step::End) {
                        test.folders.close(&test.cwd);
                    }
                    Test::look(&open, cx);
                    known.seen = disk.clone();
                    assert_eq!(test.on_disk(), disk);
                    let now = Test::text(&open, cx);
                    if before.is_unsaved {
                        assert_eq!(now, mine, "it was not saved");
                    }
                }
                Step::Take(acts) => {
                    if before.trouble.is_none() {
                        continue;
                    }
                    open.document.update(cx, Document::take_disk);
                    test.act_at_once(&open, &acts, cx);
                    let typed = Test::text(&open, cx);
                    cx.run_until_parked();
                    known.seen = disk.clone();
                    let now = Test::text(&open, cx);
                    match &disk {
                        Some(disk) if acts.is_empty() => assert_eq!(now, *disk),
                        // What was written after the answer was not given up.
                        Some(_) if typed != mine => {
                            known.assert_kept(&typed, &now, disk.as_deref());
                        }
                        Some(disk) => assert!(now == *disk || now == mine),
                        None => assert_eq!(now, typed),
                    }
                    assert_eq!(test.on_disk(), disk);
                }
                Step::Keep => {
                    if before.trouble == Some(Trouble::Changed) {
                        known.accepted = known.seen.clone();
                    }
                    open.document.update(cx, Document::keep_mine);
                    cx.run_until_parked();
                    assert_eq!(Test::text(&open, cx), mine);
                    assert_eq!(test.on_disk(), disk);
                }
            }

            let state = Test::state(&open, cx);
            let now = Test::text(&open, cx);
            // The document has taken over what it has seen, or what is wrong is told.
            if state.trouble.is_none() && known.seen.is_some() && !state.is_unsaved {
                assert_eq!(known.seen.as_ref(), Some(&now));
                known.accepted = known.seen.clone();
                known.had_one_break |= has_one_break(&now);
            }
            // Whoever closes it is asked, if the disk that it knows of has not the text.
            if !state.is_only_here {
                assert!(now.is_empty() || known.seen == Some(now));
            }
        }
        test.assert_same(&open, cx);
    });
    test.capture.expect_errors(&[]);
}
