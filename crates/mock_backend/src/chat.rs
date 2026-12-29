//! A simulation of a conversation. Claude does not run, the answer has steps given in advance, and
//! what of it is already seen is counted from the time.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use domain::{
    BackendError, ChatOptions, ClaudeState, ContextUse, Item, ItemContent, ItemId,
    Mode, Outcome, Result, ThreadStatus, ToolState, ToolUse,
};

use crate::conversation::{self, Step};

/// How long one character of an answer takes to write.
const CHARACTER: Duration = Duration::from_millis(12);

const TITLE_LENGTH: usize = 60;

const CONTEXT_MAX: u64 = 200_000;

/// Converts the time of the world to the real one.
#[derive(Clone, Copy)]
pub struct Clock {
    pub now: Duration,
    /// When the world began.
    pub origin: SystemTime,
}

impl Clock {
    fn time(&self, time: Duration) -> SystemTime {
        self.origin + time
    }
}

pub struct Chat {
    /// Only finished items, `items` adds the one that is being written.
    done: Vec<Arc<Item>>,
    /// The state that a test has given together with the items.
    given: Option<ThreadStatus>,
    options: ChatOptions,
    queue: Vec<String>,
    turn: Option<Turn>,
}

struct Turn {
    started: Duration,
    step_started: Duration,
    steps: VecDeque<Step>,
    /// The permission holds only for the step that runs now.
    is_allowed: bool,
}

impl Step {
    fn length(&self) -> Duration {
        match self {
            Self::Think(length) => *length,
            Self::Text(text) => CHARACTER * text.chars().count() as u32,
            Self::Tool(tool) => tool.elapsed.unwrap_or_default(),
            Self::Fail(_) => Duration::ZERO,
        }
    }
}

impl Turn {
    /// A tool Claude has to ask about. Reading needs no permission.
    fn asks(&self, mode: Mode) -> Option<&ToolUse> {
        match self.steps.front() {
            Some(Step::Tool(tool))
                if mode == Mode::Manual
                    && !self.is_allowed
                    && !matches!(tool.name.as_str(), "Read" | "Grep") =>
            {
                Some(tool)
            }
            _ => None,
        }
    }
}

impl Chat {
    pub fn empty() -> Self {
        Self {
            done: Vec::new(),
            given: None,
            options: ChatOptions::default(),
            queue: Vec::new(),
            turn: None,
        }
    }

    /// A thread that exists from the start. Its last message fits the time of its change.
    pub(crate) fn seeded(
        title: &str,
        status: ThreadStatus,
        modified: SystemTime,
        now: Duration,
    ) -> Self {
        let (contents, rest) = conversation::seeded(title, status);
        let count = contents.len();
        let mut chat = Self::empty();
        for (ix, content) in contents.into_iter().enumerate() {
            let before = Duration::from_secs(20) * (count - 1 - ix) as u32;
            chat.add(content, modified - before);
        }
        if status == ThreadStatus::Waiting {
            chat.options.mode = Mode::Manual;
        }
        if !rest.is_empty() {
            chat.turn = Some(Turn {
                started: now,
                step_started: now,
                steps: rest.into(),
                is_allowed: false,
            });
        }
        chat
    }

    /// The id is the order in the conversation, so an item has the same one while it is written and
    /// when it is done.
    fn item(&self, content: ItemContent, time: SystemTime) -> Arc<Item> {
        Arc::new(Item {
            id: ItemId::new(self.done.len().to_string()),
            time: Some(time),
            content,
        })
    }

    fn add(&mut self, content: ItemContent, time: SystemTime) {
        self.done.push(self.item(content, time));
    }

    /// Ends the turn, `now` is the time from the beginning of the world.
    fn end(&mut self, outcome: Outcome, now: Duration, clock: Clock) {
        if let Some(turn) = self.turn.take() {
            let elapsed = now.saturating_sub(turn.started);
            self.add(conversation::end(outcome, elapsed), clock.time(now));
        }
    }

    /// Any items in place of those of the simulation.
    pub(crate) fn give(&mut self, items: Vec<Arc<Item>>, status: ThreadStatus) {
        self.done = items;
        self.given = Some(status);
        self.turn = None;
    }

    /// The start of the first line of the first message.
    pub fn title(&self) -> Option<String> {
        self.done.iter().find_map(|item| match &item.content {
            ItemContent::User(text) => {
                let line = text.lines().next()?;
                Some(line.chars().take(TITLE_LENGTH).collect())
            }
            _ => None,
        })
    }

    pub fn status(&self) -> ThreadStatus {
        if let Some(status) = self.given {
            return status;
        }
        match (&self.turn, self.done.last().map(|item| &item.content)) {
            (Some(turn), _) if turn.asks(self.options.mode).is_some() => {
                ThreadStatus::Waiting
            }
            (Some(_), _) => ThreadStatus::Working,
            (None, Some(ItemContent::TurnEnd(end)))
                if end.outcome == Outcome::Failed =>
            {
                ThreadStatus::Failed
            }
            (None, _) => ThreadStatus::Idle,
        }
    }

    pub fn modified(&self) -> Option<SystemTime> {
        self.done.last().and_then(|item| item.time)
    }

    /// Finishes the steps whose time has come, and after an answer begins the next message of the
    /// queue.
    pub fn advance(&mut self, clock: Clock) {
        while let Some(turn) = &mut self.turn {
            let Some(step) = turn.steps.front() else {
                let ended = turn.step_started;
                self.end(Outcome::Done, ended, clock);
                if !self.queue.is_empty() {
                    let text = self.queue.remove(0);
                    self.start(text, ended, clock);
                }
                continue;
            };
            let end = turn.step_started + step.length();
            if turn.asks(self.options.mode).is_some() || clock.now < end {
                return;
            }

            let began = clock.time(turn.step_started);
            let step = step.clone();
            turn.steps.pop_front();
            turn.step_started = end;
            turn.is_allowed = false;
            match step {
                Step::Think(_) => {}
                Step::Text(text) => {
                    self.add(ItemContent::Assistant(text), clock.time(end));
                }
                Step::Tool(tool) => self.add(ItemContent::Tool(tool), began),
                // After an error the queue waits for the user.
                Step::Fail(error) => {
                    self.add(ItemContent::Error(error.into()), clock.time(end));
                    self.end(Outcome::Failed, end, clock);
                }
            }
        }
    }

    fn start(&mut self, text: String, at: Duration, clock: Clock) {
        self.turn = Some(Turn {
            started: at,
            step_started: at,
            steps: conversation::answer(&text, self.options.mode).into(),
            is_allowed: false,
        });
        self.add(ItemContent::User(text), clock.time(at));
    }

    pub fn send(&mut self, text: &str, clock: Clock) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Err(BackendError::refused("The message is empty"));
        }
        if self.turn.is_some() {
            self.queue.push(text.to_string());
        } else {
            self.start(text.to_string(), clock.now, clock);
        }
        Ok(())
    }

    pub fn stop(&mut self, clock: Clock) -> Result<()> {
        let partial = self.partial(clock);
        if self.turn.is_none() {
            return Err(BackendError::refused("The thread has already finished"));
        }
        let time = clock.time(clock.now);
        if let Some(mut content) = partial {
            if let ItemContent::Tool(tool) = &mut content {
                tool.state = ToolState::Stopped;
            }
            self.add(content, time);
        }
        self.add(ItemContent::Stopped, time);
        self.end(Outcome::Stopped, clock.now, clock);
        Ok(())
    }

    pub fn answer(
        &mut self,
        request: &str,
        is_allowed: bool,
        clock: Clock,
    ) -> Result<()> {
        let mode = self.options.mode;
        let is_asked = request == self.request_id();
        let Some((turn, mut tool)) = self
            .turn
            .as_mut()
            .filter(|_| is_asked)
            .and_then(|turn| turn.asks(mode).cloned().map(|tool| (turn, tool)))
        else {
            return Err(BackendError::refused(
                "The thread does not ask for anything",
            ));
        };
        turn.step_started = clock.now;
        if is_allowed {
            turn.is_allowed = true;
            return Ok(());
        }
        turn.steps = conversation::after_rejection().into();
        tool.elapsed = None;
        tool.output = Some("Rejected by the user".into());
        tool.state = ToolState::Failed;
        self.add(ItemContent::Tool(tool), clock.time(clock.now));
        Ok(())
    }

    /// A step can ask only once, so its place in the conversation is enough.
    fn request_id(&self) -> String {
        format!("request-{}", self.done.len())
    }

    pub(crate) fn set_options(&mut self, options: ChatOptions, clock: Clock) {
        if let Some(turn) = &mut self.turn {
            let asked = turn.asks(self.options.mode).is_some();
            // The wait for a permission does not count as work of the tool.
            if asked && turn.asks(options.mode).is_none() {
                turn.step_started = clock.now;
            }
        }
        self.options = options;
    }

    pub fn take_queued(&mut self, index: usize) -> Result<String> {
        if index >= self.queue.len() {
            return Err(BackendError::refused("The message has already been sent"));
        }
        Ok(self.queue.remove(index))
    }

    /// The step that runs, as it is seen now.
    fn partial(&self, clock: Clock) -> Option<ItemContent> {
        let turn = self.turn.as_ref()?;
        let elapsed = clock.now.saturating_sub(turn.step_started);
        match turn.steps.front()? {
            Step::Text(text) => {
                let count = elapsed.div_duration_f64(CHARACTER) as usize;
                let shown: String = text.chars().take(count).collect();
                (!shown.is_empty()).then_some(ItemContent::Assistant(shown))
            }
            Step::Tool(tool) => Some(ItemContent::Tool(ToolUse {
                state: ToolState::Running,
                output: None,
                // Whole seconds, or the item would change at each read.
                elapsed: match turn.asks(self.options.mode) {
                    Some(_) => None,
                    None => Some(Duration::from_secs(elapsed.as_secs())),
                },
                ..tool.clone()
            })),
            Step::Think(_) | Step::Fail(_) => None,
        }
    }

    pub fn items(&self, clock: Clock) -> Vec<Arc<Item>> {
        let mut items = self.done.clone();
        if let (Some(content), Some(turn)) = (self.partial(clock), &self.turn) {
            items.push(self.item(content, clock.time(turn.step_started)));
        }
        items
    }

    pub fn detail(&self, cwd: &std::path::Path) -> domain::Chat {
        let mode = self.options.mode;
        let asked = self.turn.as_ref().and_then(|turn| turn.asks(mode));
        domain::Chat {
            options: self.options,
            context: ContextUse {
                used: (18_000 + 3_500 * self.done.len() as u64).min(CONTEXT_MAX),
                max: CONTEXT_MAX,
            },
            request: asked.map(|tool| domain::PermissionRequest {
                id: self.request_id(),
                tool: tool.name.clone(),
                input: tool.input.clone(),
                cwd: cwd.to_path_buf(),
            }),
            queue: self.queue.clone(),
            claude: ClaudeState::Ready,
        }
    }
}
