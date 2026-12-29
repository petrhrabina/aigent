//! What the transcript of a conversation is made of. A finished answer is folded into the message
//! of the user, a row with the number of steps and the last message of Claude.

use std::collections::HashSet;

use domain::{Message, MessageContent};

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// The index of the message.
    Message(usize),
    Steps {
        /// The index of the message of the user that began the answer.
        turn: usize,
        count: usize,
        is_open: bool,
    },
    /// Claude is working.
    Working,
}

/// `is_working` and `is_waiting` are about the last answer, which is then not folded.
pub fn rows(
    messages: &[Message],
    is_working: bool,
    is_waiting: bool,
    open_turns: &HashSet<usize>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut start = 0;
    while start < messages.len() {
        let is_user =
            |message: &Message| matches!(message.content, MessageContent::User(_));
        let next = messages[start + 1..].iter().position(is_user);
        let end = next.map_or(messages.len(), |next| start + 1 + next);
        let is_running = end == messages.len() && (is_working || is_waiting);
        let first_step = start + usize::from(is_user(&messages[start]));
        let count = (end - first_step).saturating_sub(1);
        let has_answer =
            matches!(messages[end - 1].content, MessageContent::Assistant(_));

        if is_running || !has_answer || count == 0 {
            rows.extend((start..end).map(Row::Message));
        } else {
            let is_open = open_turns.contains(&start);
            rows.extend((start..first_step).map(Row::Message));
            rows.push(Row::Steps {
                turn: start,
                count,
                is_open,
            });
            if is_open {
                rows.extend((first_step..end - 1).map(Row::Message));
            }
            rows.push(Row::Message(end - 1));
        }
        start = end;
    }
    if is_working {
        rows.push(Row::Working);
    }
    rows
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    fn message(content: MessageContent) -> Message {
        Message {
            time: SystemTime::UNIX_EPOCH,
            content,
        }
    }

    fn user() -> Message {
        message(MessageContent::User("Do it".into()))
    }

    fn claude() -> Message {
        message(MessageContent::Assistant("Done".into()))
    }

    #[test]
    fn finished_turn_is_folded_and_the_running_one_is_not() {
        let messages = [
            user(),
            claude(),
            claude(),
            claude(),
            user(),
            claude(),
            claude(),
        ];
        let steps = |turn, count, is_open| Row::Steps {
            turn,
            count,
            is_open,
        };
        assert_eq!(
            rows(&messages, true, false, &HashSet::new()),
            [
                Row::Message(0),
                steps(0, 2, false),
                Row::Message(3),
                Row::Message(4),
                Row::Message(5),
                Row::Message(6),
                Row::Working,
            ]
        );
        assert_eq!(
            rows(&messages, false, false, &HashSet::from([4])),
            [
                Row::Message(0),
                steps(0, 2, false),
                Row::Message(3),
                Row::Message(4),
                steps(4, 1, true),
                Row::Message(5),
                Row::Message(6),
            ]
        );
    }

    #[test]
    fn turn_without_steps_or_without_an_answer_stays_whole() {
        let error = message(MessageContent::Error("Overloaded".into()));
        let messages = [user(), claude(), user(), claude(), error];
        assert_eq!(
            rows(&messages, false, false, &HashSet::new()),
            [0, 1, 2, 3, 4].map(Row::Message)
        );
        assert_eq!(rows(&[], false, false, &HashSet::new()), []);
    }
}
