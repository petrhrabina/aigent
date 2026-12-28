//! What the transcript shows of its entries: the rows. A finished turn is folded to what the user
//! said, a row that opens the steps, and the last answer; reads and searches that follow each
//! other are one row.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
};

use bridge::session::{ToolCallContent, ToolCallStatus};
use floem::reactive::SignalWith;

use crate::{
    tool::{ToolClass, class_of},
    transcript::{Entry, EntryId, EntryKind, ToolCallEntry},
};

/// Stable identifier of a row, unique within a thread. The entry is the first one of the row, or
/// of its turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum RowId {
    /// The entry itself.
    Entry(EntryId),
    /// What opens and closes the steps of a turn.
    Steps(EntryId),
    /// Reads and searches.
    Group(EntryId),
    /// The files a turn has changed.
    Changes(EntryId),
}

/// Where the transcript is scrolled to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ScrollPlace {
    /// Its end, which it follows as it grows.
    End,
    /// The row at the top, and how much of it is above.
    At(RowId, f64),
}

/// A row: what it is, and the indexes of the entries it is of. Those of [`RowId::Steps`] are the
/// steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) id: RowId,
    pub(crate) of: Range<usize>,
    /// How many tool calls and messages the steps are. Zero for another row.
    pub(crate) steps: usize,
    /// The steps show.
    pub(crate) is_open: bool,
}

impl Row {
    fn of_entry(entries: &[Entry], at: usize) -> Self {
        Self::new(RowId::Entry(entries[at].id), at..at + 1)
    }

    fn new(id: RowId, of: Range<usize>) -> Self {
        Self {
            id,
            of,
            steps: 0,
            is_open: false,
        }
    }
}

/// What a turn is made of. Its indexes count from its first entry.
#[derive(Debug, Clone, PartialEq)]
struct Shape {
    last: EntryId,
    len: usize,
    /// The number of its steps, when it can be folded.
    steps: Option<usize>,
    /// Neighbouring reads and searches.
    groups: Vec<Range<usize>>,
    /// It has changed files.
    has_changes: bool,
}

/// Makes the rows. It remembers the turns that are over, so that a message at the end of
/// thousands of entries does not look at the tool calls of all of them.
#[derive(Default)]
pub(crate) struct Turns {
    known: HashMap<EntryId, Rc<Shape>>,
}

/// How the turns are to be shown.
pub(crate) struct Shown<'a> {
    /// The rows the user has opened.
    pub(crate) open: &'a HashSet<RowId>,
    /// The agent works, so the last turn is not over.
    pub(crate) is_working: bool,
    /// These are of a subagent. The thread's own turns tell which files they have changed when
    /// they are over, and the plan of the one that runs is shown elsewhere.
    pub(crate) is_nested: bool,
}

impl Turns {
    pub(crate) fn rows(&mut self, entries: &[Entry], shown: &Shown<'_>) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut from = 0;
        while from < entries.len() {
            let to = end_of_turn(entries, from);
            self.turn(entries, from..to, shown, &mut rows);
            from = to;
        }
        rows
    }

    fn turn(
        &mut self,
        entries: &[Entry],
        turn: Range<usize>,
        shown: &Shown<'_>,
        rows: &mut Vec<Row>,
    ) {
        let from = turn.start;
        let id = entries[from].id;
        let is_last = turn.end == entries.len();
        let is_running = is_last && shown.is_working;
        let shape = self.shape(&entries[turn.clone()], is_last);
        let mut at = from;
        if is_user(&entries[from]) {
            rows.push(Row::of_entry(entries, from));
            at += 1;
        }
        let steps = shape.steps.filter(|_| !is_running);
        if let Some(steps) = steps {
            let id = RowId::Steps(id);
            let is_open = shown.open.contains(&id);
            rows.push(Row {
                steps,
                is_open,
                ..Row::new(id, at..turn.end - 1)
            });
            if !is_open {
                at = turn.end - 1;
            }
        }
        let mut groups = shape.groups.iter().peekable();
        while at < turn.end {
            while groups.next_if(|group| from + group.end <= at).is_some() {}
            let group = groups.next_if(|group| from + group.start == at);
            if let Some(group) = group {
                let of = at..from + group.end;
                at = of.end;
                let id = RowId::Group(entries[of.start].id);
                rows.push(Row {
                    is_open: shown.open.contains(&id),
                    ..Row::new(id, of)
                });
                continue;
            }
            let is_plan = matches!(entries[at].kind, EntryKind::Plan(_));
            if !(is_plan && is_running && !shown.is_nested) {
                rows.push(Row::of_entry(entries, at));
            }
            at += 1;
        }
        if shape.has_changes && !is_running && !shown.is_nested {
            rows.push(Row::new(RowId::Changes(entries[from].id), turn));
        }
    }

    fn shape(&mut self, turn: &[Entry], is_last: bool) -> Rc<Shape> {
        let (first, last) = (turn[0].id, turn[turn.len() - 1].id);
        if !is_last
            && let Some(shape) = self.known.get(&first)
            && shape.last == last
            && shape.len == turn.len()
        {
            return shape.clone();
        }
        let shape = Rc::new(Shape {
            last,
            len: turn.len(),
            steps: steps(turn),
            groups: groups(turn),
            has_changes: turn.iter().any(changes),
        });
        if !is_last {
            self.known.insert(first, shape.clone());
        }
        shape
    }
}

fn is_user(entry: &Entry) -> bool {
    matches!(entry.kind, EntryKind::User(_))
}

/// Where the turn with the entry at `from` ends.
fn end_of_turn(entries: &[Entry], from: usize) -> usize {
    let next = entries[from + 1..].iter().position(is_user);
    next.map_or(entries.len(), |next| from + 1 + next)
}

/// The indexes of the turn that has the entry `id`.
pub(crate) fn turn_of(entries: &[Entry], id: EntryId) -> Option<Range<usize>> {
    let at = entries.iter().rposition(|entry| entry.id == id)?;
    let from = entries[..=at].iter().rposition(is_user).unwrap_or(0);
    Some(from..end_of_turn(entries, from))
}

/// How many steps the turn has before its answer, if it ends with one and has any.
fn steps(turn: &[Entry]) -> Option<usize> {
    let (last, steps) = turn.split_last()?;
    let is_step = |entry: &&Entry| {
        matches!(
            entry.kind,
            EntryKind::Assistant(_)
                | EntryKind::ToolCall(_)
                | EntryKind::Question(_)
        )
    };
    let steps = steps.iter().filter(is_step).count();
    (matches!(last.kind, EntryKind::Assistant(_)) && steps > 0).then_some(steps)
}

/// Whether the entry is a tool call that has changed a file, or a subagent that has.
fn changes(entry: &Entry) -> bool {
    let EntryKind::ToolCall(tool) = &entry.kind else {
        return false;
    };
    let has_changed = tool.call.with_untracked(|call| {
        let mut content = call.content.iter();
        call.status == ToolCallStatus::Completed
            && content.any(|content| matches!(content, ToolCallContent::Diff(_)))
    });
    has_changed
        || tool.children.with_untracked(|children| {
            children.as_ref().is_some_and(|log| {
                log.entries
                    .with_untracked(|entries| entries.iter().any(changes))
            })
        })
}

fn groups(turn: &[Entry]) -> Vec<Range<usize>> {
    let mut groups: Vec<Range<usize>> = Vec::new();
    for (at, entry) in turn.iter().enumerate() {
        let EntryKind::ToolCall(tool) = &entry.kind else {
            continue;
        };
        let waits = tool.permission.with_untracked(|permission| {
            permission.as_ref().is_some_and(|asked| asked.is_pending())
        });
        // What asks has buttons, which are not to be looked for.
        if waits || tool.call.with_untracked(class_of) != ToolClass::Look {
            continue;
        }
        match groups.last_mut() {
            Some(group) if group.end == at => group.end = at + 1,
            _ => groups.push(at..at + 1),
        }
    }
    groups
}

/// What a row shows.
#[derive(Clone)]
pub(crate) enum Item {
    Entry(Entry),
    Steps {
        id: RowId,
        steps: usize,
        is_open: bool,
    },
    Group {
        id: RowId,
        tools: Vec<ToolCallEntry>,
        is_open: bool,
    },
    Changes {
        turn: EntryId,
        /// How long the turn is.
        len: usize,
    },
}

impl Item {
    /// What `row` shows of `entries`; nothing when the row is of entries that are gone.
    pub(crate) fn new(entries: &[Entry], row: &Row) -> Option<Self> {
        let Row {
            id, steps, is_open, ..
        } = *row;
        let of = entries.get(row.of.clone())?;
        Some(match id {
            RowId::Entry(_) => Self::Entry(of.first()?.clone()),
            RowId::Steps(_) => Self::Steps { id, steps, is_open },
            RowId::Group(_) => Self::Group {
                id,
                tools: of
                    .iter()
                    .filter_map(|entry| match &entry.kind {
                        EntryKind::ToolCall(tool) => Some(tool.clone()),
                        _ => None,
                    })
                    .collect(),
                is_open,
            },
            RowId::Changes(turn) => Self::Changes {
                turn,
                len: of.len(),
            },
        })
    }

    /// Whether `other`, of the same row, shows the same. An entry changes in its signals.
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Entry(_), Self::Entry(_)) => true,
            (
                Self::Steps { steps, is_open, .. },
                Self::Steps {
                    steps: other,
                    is_open: other_open,
                    ..
                },
            ) => steps == other && is_open == other_open,
            (
                Self::Group { tools, is_open, .. },
                Self::Group {
                    tools: other,
                    is_open: other_open,
                    ..
                },
            ) => tools.len() == other.len() && is_open == other_open,
            (Self::Changes { len, .. }, Self::Changes { len: other, .. }) => {
                len == other
            }
            _ => false,
        }
    }
}

/// What to do so that a place in the transcript shows, whose row is not there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Mend {
    /// It is in the steps this row can open.
    Open(RowId),
    /// This is the nearest place.
    Move(ScrollPlace),
}

/// Looks after `place` when the rows change: what the user reads is not to go away.
pub(crate) fn mend(
    entries: &[Entry],
    rows: &[Row],
    place: ScrollPlace,
) -> Option<Mend> {
    let ScrollPlace::At(row, _) = place else {
        return None;
    };
    if rows.iter().any(|of| of.id == row) {
        return None;
    }
    let (RowId::Entry(id)
    | RowId::Group(id)
    | RowId::Steps(id)
    | RowId::Changes(id)) = row;
    let at = match row {
        // The turn works again: its last entry.
        RowId::Changes(_) => turn_of(entries, id)?.end - 1,
        _ => entries.iter().rposition(|entry| entry.id == id)?,
    };
    // The steps row of a turn that works again: what comes after the message of the user.
    let at = if row == RowId::Steps(id) { at + 1 } else { at };
    for of in rows {
        if matches!(of.id, RowId::Steps(_)) {
            if of.of.contains(&at) && !of.is_open {
                return Some(Mend::Open(of.id));
            }
        } else if of.of.end > at {
            return Some(Mend::Move(ScrollPlace::At(of.id, 0.0)));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use bridge::session::{ContentBlock, ToolCall, ToolCallId, ToolKind};
    use floem::reactive::Scope;

    use super::{Mend, Row, RowId, ScrollPlace, Shown, Turns, mend, turn_of};
    use crate::transcript::{
        Entry, EntryId, EntryKind, Log, Speaker, ToolCallEntry,
    };

    /// `u` is a message of the user, `a` one of the agent, `t` a thought, `r` a read, `c` a
    /// command.
    fn log(script: &str) -> Vec<Entry> {
        let scope = Scope::new();
        let log = Log::new(scope, None);
        for (at, what) in script.chars().enumerate() {
            let text = ContentBlock::text(what.to_string());
            let id = Some(at.to_string());
            match what {
                'u' => log.append(Speaker::User, id, &text),
                'a' => log.append(Speaker::Assistant, id, &text),
                't' => log.append(Speaker::Thought, id, &text),
                _ => {
                    let call = ToolCall {
                        tool_call_id: ToolCallId::from(at.to_string()),
                        kind: match what {
                            'r' => ToolKind::Read,
                            _ => ToolKind::Execute,
                        },
                        ..ToolCall::default()
                    };
                    let tool = ToolCallEntry::new(scope, call, None);
                    log.push(EntryKind::ToolCall(tool));
                }
            }
        }
        floem::reactive::SignalGet::get_untracked(&log.entries)
    }

    /// `>` is the row of closed steps, `v` of open ones, `R` a group; the rest is as in `log`.
    fn shown(entries: &[Entry], rows: &[Row], script: &str) -> String {
        let rows = rows.iter().map(|row| match row.id {
            RowId::Steps(_) if row.is_open => format!("v{}", row.steps),
            RowId::Steps(_) => format!(">{}", row.steps),
            RowId::Group(_) => format!("R{}", row.of.len()),
            RowId::Changes(_) => "!".to_string(),
            RowId::Entry(id) => {
                assert_eq!(entries[row.of.start].id, id);
                script[row.of.clone()].to_string()
            }
        });
        rows.collect()
    }

    fn rows(script: &str, open: &[u64], is_working: bool) -> String {
        let entries = log(script);
        let open: HashSet<_> =
            open.iter().map(|id| RowId::Steps(EntryId(*id))).collect();
        let how = Shown {
            open: &open,
            is_working,
            is_nested: true,
        };
        let mut turns = Turns::default();
        let rows = turns.rows(&entries, &how);
        assert_eq!(rows, turns.rows(&entries, &how), "what is remembered");
        shown(&entries, &rows, script)
    }

    #[test]
    fn a_finished_turn_is_folded_to_its_message_and_its_answer() {
        assert_eq!(rows("utacrra", &[], false), "u>4a");
        assert_eq!(rows("utacrra", &[], true), "utacR2a", "it still runs");
        assert_eq!(rows("utacrra", &[1], false), "uv4tacR2a");
        assert_eq!(rows("ucauca", &[], true), "u>1auca");
        assert_eq!(rows("ucauca", &[4], false), "u>1auv1ca");
    }

    #[test]
    fn a_turn_without_steps_or_without_an_answer_is_not_folded() {
        assert_eq!(rows("ua", &[], false), "ua");
        assert_eq!(rows("uta", &[], false), "uta");
        assert_eq!(rows("uac", &[], false), "uac");
        assert_eq!(rows("ucuca", &[], false), "ucu>1a");
        assert_eq!(rows("", &[], false), "");
        // What a subagent does has no message of the user.
        assert_eq!(rows("aca", &[], false), ">2a");
    }

    #[test]
    fn reads_that_follow_each_other_are_one_row() {
        assert_eq!(rows("urcrrrtr", &[], true), "uR1cR3tR1");
        assert_eq!(rows("ura", &[1], false), "uv1R1a");
    }

    #[test]
    fn a_place_whose_row_is_gone_is_mended() {
        let entries = log("ucrrauca");
        let none = HashSet::new();
        let rows = |is_working| {
            let how = Shown {
                open: &none,
                is_working,
                is_nested: true,
            };
            Turns::default().rows(&entries, &how)
        };
        let place = |id| ScrollPlace::At(id, 3.0);
        let of = |number| RowId::Entry(EntryId(number));
        let folded = rows(false);
        assert_eq!(mend(&entries, &folded, ScrollPlace::End), None);
        assert_eq!(mend(&entries, &folded, place(of(1))), None);
        let open = Some(Mend::Open(RowId::Steps(EntryId(1))));
        assert_eq!(mend(&entries, &folded, place(of(2))), open);
        let group = RowId::Group(EntryId(3));
        assert_eq!(mend(&entries, &folded, place(group)), open);
        let steps = RowId::Steps(EntryId(6));
        let next = Mend::Move(ScrollPlace::At(of(7), 0.0));
        assert_eq!(mend(&entries, &rows(true), place(steps)), Some(next));
        assert_eq!(mend(&entries, &folded, place(of(99))), None);
        assert_eq!(turn_of(&entries, EntryId(4)), Some(0..5));
        assert_eq!(turn_of(&entries, EntryId(8)), Some(5..8));
    }
}
