//! What the transcript of a conversation is made of. A finished answer is folded into the message
//! of the user, a row with the number of steps and the last message of Claude.

use std::collections::HashSet;
use std::sync::Arc;

use transcript::{Item, ItemContent, ItemId};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Row {
    /// The index of the item.
    Item(usize),
    Steps {
        /// The item that began the turn, mostly the message of the user.
        turn: ItemId,
        count: usize,
        is_open: bool,
    },
    /// Claude is working.
    Working,
}

/// `is_working` and `is_waiting` are about the last turn, which is then not folded.
pub(crate) fn rows(
    items: &[Arc<Item>],
    is_working: bool,
    is_waiting: bool,
    open_turns: &HashSet<ItemId>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut start = 0;
    while start < items.len() {
        let is_user = |item: &Item| matches!(item.content, ItemContent::User(_));
        let next = items[start + 1..].iter().position(|item| is_user(item));
        let next = next.map_or(items.len(), |next| start + 1 + next);
        let is_running = next == items.len() && (is_working || is_waiting);
        // The end of the turn is a row only when it has something to say.
        let is_end = |item: &Item| matches!(item.content, ItemContent::TurnEnd(_));
        let end = next - usize::from(is_end(&items[next - 1]));
        let first_step = start + usize::from(is_user(&items[start]));
        let count = end.saturating_sub(first_step + 1);
        let has_answer = end > start
            && matches!(items[end - 1].content, ItemContent::Assistant(_));

        if is_running || !has_answer || count == 0 {
            rows.extend((start..end).map(Row::Item));
        } else {
            let turn = items[start].id.clone();
            let is_open = open_turns.contains(&turn);
            rows.extend((start..first_step).map(Row::Item));
            rows.push(Row::Steps {
                turn,
                count,
                is_open,
            });
            if is_open {
                rows.extend((first_step..end - 1).map(Row::Item));
            }
            rows.push(Row::Item(end - 1));
        }
        rows.extend(
            (end..next)
                .filter(|ix| says_something(&items[*ix]))
                .map(Row::Item),
        );
        start = next;
    }
    if is_working {
        rows.push(Row::Working);
    }
    rows
}

fn says_something(item: &Item) -> bool {
    match &item.content {
        ItemContent::TurnEnd(end) => {
            end.elapsed.is_some() || end.cost_usd.is_some() || !end.edits.is_empty()
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use transcript::{Outcome, TurnEnd};

    use super::*;

    fn items(contents: &[ItemContent]) -> Vec<Arc<Item>> {
        let contents = contents.iter().enumerate();
        contents
            .map(|(ix, content)| {
                Arc::new(Item {
                    id: ItemId::new(ix.to_string()),
                    time: None,
                    content: content.clone(),
                })
            })
            .collect()
    }

    fn user() -> ItemContent {
        ItemContent::User("Do it".into())
    }

    fn claude() -> ItemContent {
        ItemContent::Assistant("Done".into())
    }

    fn end(cost_usd: Option<f64>) -> ItemContent {
        ItemContent::TurnEnd(TurnEnd {
            outcome: Outcome::Done,
            elapsed: None,
            cost_usd,
            edits: Vec::new(),
        })
    }

    #[test]
    fn finished_turn_is_folded_and_the_running_one_is_not() {
        let items = items(&[
            user(),
            claude(),
            claude(),
            claude(),
            user(),
            claude(),
            claude(),
        ]);
        let steps = |turn: &str, count, is_open| Row::Steps {
            turn: ItemId::new(turn),
            count,
            is_open,
        };
        assert_eq!(
            rows(&items, true, false, &HashSet::new()),
            [
                Row::Item(0),
                steps("0", 2, false),
                Row::Item(3),
                Row::Item(4),
                Row::Item(5),
                Row::Item(6),
                Row::Working,
            ]
        );
        assert_eq!(
            rows(&items, false, false, &HashSet::from([ItemId::new("4")])),
            [
                Row::Item(0),
                steps("0", 2, false),
                Row::Item(3),
                Row::Item(4),
                steps("4", 1, true),
                Row::Item(5),
                Row::Item(6),
            ]
        );
    }

    #[test]
    fn end_of_a_turn_is_shown_only_with_numbers() {
        let items = items(&[
            user(),
            claude(),
            claude(),
            end(Some(0.1)),
            user(),
            claude(),
            end(None),
            end(None),
        ]);
        let steps = Row::Steps {
            turn: ItemId::new("0"),
            count: 1,
            is_open: false,
        };
        let shown = rows(&items, false, false, &HashSet::new());
        assert_eq!(
            shown[..4],
            [Row::Item(0), steps, Row::Item(2), Row::Item(3)]
        );
        assert_eq!(shown.len(), 7);
    }

    #[test]
    fn turn_without_steps_or_without_an_answer_stays_whole() {
        let error = ItemContent::Error("Overloaded".into());
        let items = items(&[user(), claude(), user(), claude(), error]);
        assert_eq!(
            rows(&items, false, false, &HashSet::new()),
            [0, 1, 2, 3, 4].map(Row::Item)
        );
        assert_eq!(rows(&[], false, false, &HashSet::new()), []);
    }
}
