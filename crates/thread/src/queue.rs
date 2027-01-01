//! The messages that wait until Claude gets them, and the rules of when each one leaves. Nothing here
//! knows Claude: who has the conversation says what it does now by a [`Moment`].

use serde::{Deserialize, Serialize};

/// When Claude gets a message that was written while it works. The first ones leave sooner.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum SendMode {
    /// Inside of the turn, after the next step. The turn goes on.
    Now,
    /// After the turn, even when something goes on in the background. Those that wait together leave as one
    /// message.
    #[default]
    AfterTurn,
    /// When all is done, also in the background, and Claude wants nothing. One after another, each with a
    /// turn of its own.
    WhenDone,
}

/// What a message waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// Claude Code has it and Claude reads it after the next step.
    Step,
    /// The end of the turn.
    Turn,
    /// This many commands and subagents in the background.
    Background(usize),
    /// The user, because of this: Claude was stopped, or has failed.
    Failed(&'static str),
    /// The answer of the user to what Claude asks for.
    Request,
    /// The last answer of Claude ends with a question, so the next message is likely to be an answer.
    Question,
    /// A moment after something has ended in the background: Claude can begin to speak of it by itself.
    Settling,
}

/// What Claude does just now, as far as the queue cares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is another thing to wait for and they hold together"
)]
pub struct Moment {
    /// Claude works on an answer, or a message is on its way to it.
    pub is_in_turn: bool,
    /// The answer can take in another message. One that is only beginning or is being stopped cannot.
    pub takes_more: bool,
    /// It waits for the user.
    pub has_request: bool,
    /// How many commands and subagents run in the background.
    pub background: usize,
    /// Claude can still begin to speak by itself.
    pub is_settling: bool,
    /// Its last answer ends with a question.
    pub has_question: bool,
}

/// The messages that wait.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Queue {
    /// In the order in which they are sent.
    pub messages: Vec<Queued>,
    /// Why they wait for the user instead, such as after an error.
    pub held: Option<&'static str>,
    last: u64,
}

/// A message that waits.
#[derive(Clone, Debug, PartialEq)]
pub struct Queued {
    /// Stays the same while the others are sent.
    pub id: u64,
    /// As it was written.
    pub text: String,
    /// When Claude gets it.
    pub mode: SendMode,
    stage: Stage,
    /// It goes on after a stop, so those that were held do not join it.
    is_alone: bool,
}

/// How far a message is on its way into a turn.
#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Waits,
    /// It is just being handed over.
    Leaves,
    /// Claude Code has it under this id, Claude has not read it yet.
    Given(String),
}

/// What is to be done for the messages whose time has come.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    /// These begin a turn together and are not in the queue any more, see [`joined`].
    Begin(Vec<Queued>),
    /// This one goes into the turn that runs. It stays in the queue until Claude reads it.
    HandOver {
        /// That of the [`Queued`].
        id: u64,
        /// The message.
        text: String,
    },
}

impl Queued {
    /// It is not only here any more: it was handed over, and Claude need not have read it yet.
    #[must_use]
    pub fn is_given(&self) -> bool {
        self.stage != Stage::Waits
    }

    /// What Claude Code knows it by, once it has it.
    pub(crate) fn given_as(&self) -> Option<&str> {
        match &self.stage {
            Stage::Given(name) => Some(name),
            Stage::Waits | Stage::Leaves => None,
        }
    }

    /// A command of Claude Code has to be at the beginning of a message, and takes all of the rest.
    fn leaves_alone(&self) -> bool {
        self.is_alone || self.text.starts_with('/')
    }
}

impl Queue {
    /// Adds a message after the others that leave the same way.
    pub fn push(&mut self, mode: SendMode, text: String) -> u64 {
        let before = self.messages.iter().rposition(|it| it.mode <= mode);
        let place = before.map_or(0, |it| it + 1);
        self.insert(place, mode, text)
    }

    /// Adds a message that the user goes on with after a stop or an error: the first of all, and by itself.
    pub(crate) fn push_first(&mut self, mode: SendMode, text: String) -> u64 {
        self.held = None;
        let id = self.insert(0, mode, text);
        self.messages[0].is_alone = true;
        id
    }

    fn insert(&mut self, place: usize, mode: SendMode, text: String) -> u64 {
        self.last += 1;
        let queued = Queued {
            id: self.last,
            text,
            mode,
            stage: Stage::Waits,
            is_alone: false,
        };
        self.messages.insert(place, queued);
        self.last
    }

    /// Lets the messages wait for the user. An empty queue has nothing to wait with.
    pub fn hold(&mut self, why: &'static str) {
        if !self.messages.is_empty() {
            self.held = Some(why);
        }
    }

    /// What the message waits for. `None` when it can leave at once.
    #[must_use]
    pub fn waits_for(&self, message: &Queued, now: &Moment) -> Option<Hold> {
        if message.is_given() {
            return Some(Hold::Step);
        }
        self.holds(message.mode, now)
    }

    /// What one that is sent this way would wait for now.
    #[must_use]
    pub fn holds(&self, mode: SendMode, now: &Moment) -> Option<Hold> {
        if let Some(why) = self.held {
            return Some(Hold::Failed(why));
        }
        // One that was handed over can begin a turn of its own, when the other one ends before it.
        let is_in_turn =
            now.is_in_turn || self.messages.iter().any(Queued::is_given);
        match mode {
            SendMode::Now if is_in_turn && now.has_request => Some(Hold::Request),
            SendMode::Now => (is_in_turn && !now.takes_more).then_some(Hold::Turn),
            SendMode::AfterTurn => is_in_turn.then_some(Hold::Turn),
            SendMode::WhenDone if now.has_request => Some(Hold::Request),
            SendMode::WhenDone if is_in_turn => Some(Hold::Turn),
            SendMode::WhenDone if now.background > 0 => {
                Some(Hold::Background(now.background))
            }
            SendMode::WhenDone if now.is_settling => Some(Hold::Settling),
            SendMode::WhenDone => now.has_question.then_some(Hold::Question),
        }
    }

    /// Takes out the messages whose time has come.
    pub fn next(&mut self, now: &Moment) -> Option<Next> {
        let is_in_turn =
            now.is_in_turn || self.messages.iter().any(Queued::is_given);
        if is_in_turn {
            // They are handed over one after another, so that they stay in their order.
            if self.messages.iter().any(|it| it.stage == Stage::Leaves) {
                return None;
            }
            let waits = |it: &Queued| it.mode == SendMode::Now && !it.is_given();
            let place = self.messages.iter().position(waits)?;
            if self.waits_for(&self.messages[place], now).is_some() {
                return None;
            }
            let message = &mut self.messages[place];
            message.stage = Stage::Leaves;
            return Some(Next::HandOver {
                id: message.id,
                text: message.text.clone(),
            });
        }
        let first = self.messages.first()?;
        if self.waits_for(first, now).is_some() {
            return None;
        }
        let joins =
            |it: &&Queued| it.mode == SendMode::AfterTurn && !it.leaves_alone();
        let count = self.messages.iter().take_while(joins).count().max(1);
        Some(Next::Begin(self.messages.drain(..count).collect()))
    }

    /// Takes back those that were not sent after all. They are the first ones again.
    pub fn give_back(&mut self, messages: Vec<Queued>) {
        self.messages.splice(0..0, messages);
    }

    /// Claude Code has taken the message over and knows it by this name. `false` when it is not here.
    pub fn given(&mut self, id: u64, name: String) -> bool {
        let message = self.messages.iter_mut().find(|it| it.id == id);
        let is_here = message.is_some();
        if let Some(message) = message {
            message.stage = Stage::Given(name);
        }
        is_here
    }

    /// Claude has read the message that has this name, so it is not here any more.
    pub fn read(&mut self, name: &str) -> Option<String> {
        let mut messages = self.messages.iter();
        let place = messages.position(|it| it.given_as() == Some(name))?;
        Some(self.remove(place))
    }

    /// Claude will not read the message with this name, so it waits again.
    pub(crate) fn returned(&mut self, name: &str) -> bool {
        let mut messages = self.messages.iter_mut();
        let message = messages.find(|it| it.given_as() == Some(name));
        let is_here = message.is_some();
        if let Some(message) = message {
            message.stage = Stage::Waits;
        }
        is_here
    }

    /// The message was not handed over after all, or was taken back.
    pub(crate) fn given_back(&mut self, id: u64) {
        let mut messages = self.messages.iter_mut();
        if let Some(message) = messages.find(|it| it.id == id) {
            message.stage = Stage::Waits;
        }
    }

    /// Claude will read none of those that it was handed. Says whether there were any.
    pub fn return_all(&mut self) -> bool {
        let mut is_any = false;
        for message in &mut self.messages {
            is_any |= message.is_given();
            message.stage = Stage::Waits;
        }
        is_any
    }

    /// The message with the id, as long as it is here.
    #[must_use]
    pub fn find(&self, id: u64) -> Option<&Queued> {
        self.messages.iter().find(|it| it.id == id)
    }

    /// Takes the message out and returns its text.
    pub fn take(&mut self, id: u64) -> Option<String> {
        let place = self.messages.iter().position(|it| it.id == id)?;
        Some(self.remove(place))
    }

    fn remove(&mut self, place: usize) -> String {
        let taken = self.messages.remove(place);
        if self.messages.is_empty() {
            self.held = None;
        }
        taken.text
    }

    /// Moves the message before the one that is ahead of it and leaves the same way. `false` when it is not
    /// here.
    pub fn raise(&mut self, id: u64) -> bool {
        let Some(place) = self.messages.iter().position(|it| it.id == id) else {
            return false;
        };
        if self.can_raise(place) {
            self.messages.swap(place, place - 1);
        }
        true
    }

    /// Whether [`Self::raise`] would move the message at this place.
    #[must_use]
    pub fn can_raise(&self, place: usize) -> bool {
        let Some(before) = place.checked_sub(1) else {
            return false;
        };
        let (before, message) = (&self.messages[before], &self.messages[place]);
        before.mode == message.mode && !before.is_given() && !message.is_given()
    }

    /// The message is sent now in place of when it would be, and the others go on after it. `false` when it
    /// is not here, or is on its way already.
    pub fn hurry(&mut self, id: u64) -> bool {
        let place = self.messages.iter().position(|it| it.id == id);
        let Some(place) = place.filter(|it| !self.messages[*it].is_given()) else {
            return false;
        };
        let mut message = self.messages.remove(place);
        (message.mode, message.is_alone) = (SendMode::Now, true);
        let given = self.messages.iter().take_while(|it| it.is_given()).count();
        self.messages.insert(given, message);
        self.held = None;
        true
    }
}

/// One message of those that leave together.
#[must_use]
pub fn joined(messages: &[Queued]) -> String {
    let texts: Vec<_> = messages.iter().map(|it| it.text.as_str()).collect();
    texts.join("\n\n")
}

/// Whether the text ends with a question, whatever Markdown, quotes and brackets are after it.
#[must_use]
pub fn ends_with_question(text: &str) -> bool {
    let is_around =
        |it: char| it.is_whitespace() || "*_~`\"'”“’‘»«)]}>".contains(it);
    text.trim_end_matches(is_around).ends_with(['?', '？'])
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: Moment = Moment {
        is_in_turn: false,
        takes_more: false,
        has_request: false,
        background: 0,
        is_settling: false,
        has_question: false,
    };
    const WORKS: Moment = Moment {
        is_in_turn: true,
        takes_more: true,
        ..IDLE
    };

    fn queue(messages: &[(SendMode, &str)]) -> Queue {
        let mut queue = Queue::default();
        for (mode, text) in messages {
            queue.push(*mode, (*text).to_string());
        }
        queue
    }

    fn texts(queue: &Queue) -> Vec<&str> {
        queue.messages.iter().map(|it| it.text.as_str()).collect()
    }

    /// What would begin a turn now.
    fn begun(queue: &mut Queue, now: &Moment) -> Option<String> {
        match queue.next(now)? {
            Next::Begin(messages) => Some(joined(&messages)),
            Next::HandOver { .. } => panic!("no turn runs"),
        }
    }

    #[test]
    fn each_way_waits_for_its_own_things() {
        use SendMode::{AfterTurn, Now, WhenDone};
        let asks = |now| Moment {
            has_request: true,
            ..now
        };
        let background = Moment {
            background: 2,
            is_settling: true,
            has_question: true,
            ..IDLE
        };
        let settling = Moment {
            background: 0,
            ..background
        };
        let question = Moment {
            is_settling: false,
            ..settling
        };
        let begins = Moment {
            takes_more: false,
            ..WORKS
        };
        let turn = Some(Hold::Turn);
        let request = Some(Hold::Request);
        for (now, expected) in [
            (IDLE, [None, None, None]),
            (WORKS, [None, turn, turn]),
            (begins, [turn, turn, turn]),
            (asks(WORKS), [request, turn, request]),
            // A subagent in the background asks.
            (asks(background), [None, None, request]),
            (background, [None, None, Some(Hold::Background(2))]),
            (settling, [None, None, Some(Hold::Settling)]),
            (question, [None, None, Some(Hold::Question)]),
        ] {
            let queue = Queue::default();
            let holds = [Now, AfterTurn, WhenDone].map(|it| queue.holds(it, &now));
            assert_eq!(holds, expected, "{now:?}");
        }
        let mut held = queue(&[(WhenDone, "a")]);
        held.hold("Claude was stopped");
        for mode in [Now, AfterTurn, WhenDone] {
            let expected = Some(Hold::Failed("Claude was stopped"));
            assert_eq!(held.holds(mode, &IDLE), expected);
        }
        assert_eq!(held.next(&IDLE), None);
    }

    #[test]
    fn what_was_sent_leaves_as_one_before_the_queue() {
        let mut queue = queue(&[
            (SendMode::WhenDone, "q1"),
            (SendMode::AfterTurn, "a"),
            (SendMode::WhenDone, "q2"),
            (SendMode::AfterTurn, "b\nc"),
        ]);
        assert_eq!(texts(&queue), ["a", "b\nc", "q1", "q2"]);
        assert_eq!(queue.next(&WORKS), None);
        let background = Moment {
            background: 1,
            ..IDLE
        };
        let first = begun(&mut queue, &background);
        assert_eq!(first.as_deref(), Some("a\n\nb\nc"));
        assert_eq!(begun(&mut queue, &background), None);
        assert_eq!(begun(&mut queue, &IDLE).as_deref(), Some("q1"));
        assert_eq!(begun(&mut queue, &IDLE).as_deref(), Some("q2"));
        assert_eq!(begun(&mut queue, &IDLE), None);
    }

    #[test]
    fn a_command_is_not_joined() {
        let sent = |text| (SendMode::AfterTurn, text);
        let mut queue =
            queue(&[sent("a"), sent("b"), sent("/compact"), sent("c"), sent("d")]);
        for expected in ["a\n\nb", "/compact", "c\n\nd"] {
            assert_eq!(begun(&mut queue, &IDLE).as_deref(), Some(expected));
        }
    }

    #[test]
    fn the_message_after_a_stop_goes_first_and_alone() {
        let sent = |text| (SendMode::AfterTurn, text);
        let mut queue = queue(&[sent("a"), sent("b"), (SendMode::WhenDone, "q")]);
        queue.hold("Claude was stopped");
        queue.push_first(SendMode::AfterTurn, "new".into());
        assert_eq!(queue.held, None);
        for expected in ["new", "a\n\nb", "q"] {
            assert_eq!(begun(&mut queue, &IDLE).as_deref(), Some(expected));
        }
        queue.hold("nothing waits");
        assert_eq!(queue.held, None);
    }

    #[test]
    fn one_sent_now_stays_until_claude_reads_it() {
        let mut queue = queue(&[(SendMode::WhenDone, "q"), (SendMode::Now, "now")]);
        let Some(Next::HandOver { id, text }) = queue.next(&WORKS) else {
            panic!("{queue:?}")
        };
        assert_eq!(text, "now");
        assert_eq!(queue.next(&WORKS), None, "it is on its way");
        assert!(queue.given(id, "m1".into()));
        let message = queue.find(id).unwrap();
        assert_eq!(queue.waits_for(message, &WORKS), Some(Hold::Step));
        // The turn can end before it, then Claude Code begins another one with it.
        assert_eq!(queue.next(&IDLE), None);
        assert_eq!(queue.holds(SendMode::AfterTurn, &IDLE), Some(Hold::Turn));
        assert_eq!(queue.read("m2"), None);
        assert_eq!(queue.read("m1").as_deref(), Some("now"));
        assert_eq!(begun(&mut queue, &IDLE).as_deref(), Some("q"));

        // What Claude has not read waits again.
        let id = queue.push(SendMode::Now, "again".into());
        queue.next(&WORKS);
        queue.given(id, "m3".into());
        assert!(!queue.returned("m1"));
        assert!(queue.returned("m3"));
        assert!(!queue.return_all());
        assert!(matches!(queue.next(&WORKS), Some(Next::HandOver { .. })));
        assert!(queue.return_all());
        assert_eq!(begun(&mut queue, &IDLE).as_deref(), Some("again"));
    }

    #[test]
    fn messages_move_only_among_those_of_the_same_way() {
        let mut queue = queue(&[
            (SendMode::Now, "now"),
            (SendMode::AfterTurn, "a"),
            (SendMode::AfterTurn, "b"),
            (SendMode::WhenDone, "q"),
        ]);
        let id = |queue: &Queue, text: &str| {
            queue.messages.iter().find(|it| it.text == text).unwrap().id
        };
        for text in ["b", "b", "q"] {
            let id = id(&queue, text);
            assert!(queue.raise(id));
        }
        assert_eq!(texts(&queue), ["now", "b", "a", "q"]);
        assert!(!queue.raise(100));

        queue.hold("Claude was stopped");
        let q = id(&queue, "q");
        assert!(queue.hurry(q));
        assert_eq!(
            (texts(&queue), queue.held),
            (vec!["q", "now", "b", "a"], None)
        );
        assert!(matches!(queue.next(&WORKS), Some(Next::HandOver { .. })));
        assert!(!queue.hurry(q), "it is on its way already");
        assert!(!queue.can_raise(1));

        for text in ["q", "now", "b"] {
            let id = id(&queue, text);
            assert_eq!(queue.take(id).as_deref(), Some(text));
        }
        queue.hold("Claude was stopped");
        let a = id(&queue, "a");
        queue.take(a);
        assert_eq!(queue.held, None, "nothing waits");
    }

    #[test]
    fn those_that_were_not_sent_are_the_first_again() {
        let mut queue =
            queue(&[(SendMode::AfterTurn, "a"), (SendMode::AfterTurn, "b")]);
        let Some(Next::Begin(messages)) = queue.next(&IDLE) else {
            panic!("{queue:?}")
        };
        queue.push(SendMode::AfterTurn, "c".into());
        queue.give_back(messages);
        assert_eq!(texts(&queue), ["a", "b", "c"]);
    }

    #[test]
    fn a_question_is_known_behind_what_is_around_it() {
        for (text, expected) in [
            ("Shall I go on?", true),
            ("**Shall I go on?**\n", true),
            ("(Or is it \"done?\")", true),
            ("Mám pokračovat?”", true),
            ("Is it? It is.", false),
            ("Done", false),
            ("", false),
        ] {
            assert_eq!(ends_with_question(text), expected, "{text}");
        }
    }
}
