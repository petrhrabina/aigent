//! A simulation of a conversation. Claude does not run, the answer has steps given in advance, and
//! what of it is already seen is counted from the time.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use domain::{
    BackendError, ChatOption, ChatOptions, ClaudeState, ContextUse, Decision,
    FileEdit, Grant, Item, ItemContent, ItemId, Mode, Model, Outcome, Permission,
    Queue, Queued, Request, RequestKind, Result, ThreadStatus, ToolState, ToolUse,
    begins_anew,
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
    queue: Queue,
    last_queued: u64,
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
            Self::Text(text) => {
                let count = text.chars().count();
                CHARACTER * u32::try_from(count).unwrap_or(u32::MAX)
            }
            Self::Tool(tool) => tool.elapsed.unwrap_or_default(),
            Self::Fail(_) => Duration::ZERO,
        }
    }
}

impl Turn {
    /// A tool Claude has to ask about. Reading needs no permission.
    fn asks(&self, mode: Mode) -> Option<&ToolUse> {
        match self.steps.front() {
            Some(Step::Tool(tool)) if !self.is_allowed => {
                let asks = match tool.name.as_str() {
                    "Read" | "Grep" => false,
                    "Edit" => mode == Mode::Ask,
                    _ => matches!(mode, Mode::Ask | Mode::AcceptEdits),
                };
                asks.then_some(tool)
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
            options: ChatOptions {
                mode: Mode::Auto,
                model: Some("opus".into()),
                effort: Some("medium".into()),
            },
            queue: Queue::default(),
            last_queued: 0,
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
        let ages = (0..contents.len() as u64).rev();
        let mut chat = Self::empty();
        for (age, content) in ages.zip(contents) {
            let before = Duration::from_secs(20 * age);
            chat.add(content, modified - before);
        }
        if status == ThreadStatus::Waiting {
            chat.options.mode = Mode::Ask;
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
            let end = conversation::end(outcome, elapsed, self.edits());
            self.add(end, clock.time(now));
        }
    }

    /// What the last turn has changed. A made-up answer changes a file at most once.
    fn edits(&self) -> Vec<FileEdit> {
        let turn = self.done.iter().rev();
        let turn =
            turn.take_while(|it| !matches!(it.content, ItemContent::TurnEnd(_)));
        let edits = turn.filter_map(|item| match &item.content {
            ItemContent::Tool(tool) => tool.edit.clone(),
            _ => None,
        });
        edits.collect()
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
                if !self.queue.messages.is_empty() {
                    let next = self.queue.messages.remove(0);
                    self.start(next.text, ended, clock);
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
                    self.hold("The last answer has failed");
                }
            }
        }
    }

    fn hold(&mut self, why: &str) {
        self.queue.held = (!self.queue.messages.is_empty()).then(|| why.to_string());
    }

    fn start(&mut self, text: String, at: Duration, clock: Clock) {
        self.queue.held = None;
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
        if begins_anew(text) {
            return Err(BackendError::refused("Start a new thread instead"));
        }
        if self.turn.is_some() {
            self.last_queued += 1;
            self.queue.messages.push(Queued {
                id: self.last_queued,
                text: text.to_string(),
            });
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
        self.hold("Claude was stopped");
        Ok(())
    }

    pub fn answer(
        &mut self,
        request: &str,
        decision: &Decision,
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
        if let Decision::Allow | Decision::AllowAlways = decision {
            turn.is_allowed = true;
            if *decision == Decision::AllowAlways {
                self.options.mode = Mode::AcceptEdits;
            }
            return Ok(());
        }
        turn.steps = conversation::after_rejection().into();
        tool.elapsed = None;
        tool.edit = None;
        tool.output = Some("Rejected by the user".into());
        tool.state = ToolState::Failed;
        self.add(ItemContent::Tool(tool), clock.time(clock.now));
        Ok(())
    }

    /// A step can ask only once, so its place in the conversation is enough.
    fn request_id(&self) -> String {
        format!("request-{}", self.done.len())
    }

    pub(crate) fn set_option(&mut self, option: ChatOption, clock: Clock) {
        let before = self.options.mode;
        match option {
            ChatOption::Mode(mode) => self.options.mode = mode,
            ChatOption::Model(model) => self.options.model = model,
            ChatOption::Effort(effort) => self.options.effort = effort,
        }
        if let Some(turn) = &mut self.turn {
            let asked = turn.asks(before).is_some();
            // The wait for a permission does not count as work of the tool.
            if asked && turn.asks(self.options.mode).is_none() {
                turn.step_started = clock.now;
            }
        }
    }

    fn place(&self, id: u64) -> Result<usize> {
        let place = self.queue.messages.iter().position(|it| it.id == id);
        place.ok_or_else(|| {
            BackendError::refused("The message is not in the queue any more")
        })
    }

    pub fn take_queued(&mut self, id: u64) -> Result<String> {
        let taken = self.queue.messages.remove(self.place(id)?);
        if self.queue.messages.is_empty() {
            self.queue.held = None;
        }
        Ok(taken.text)
    }

    pub(crate) fn raise_queued(&mut self, id: u64) -> Result<()> {
        let place = self.place(id)?;
        self.queue.messages.swap(place, place.saturating_sub(1));
        Ok(())
    }

    pub(crate) fn send_queued(&mut self, id: u64, clock: Clock) -> Result<()> {
        let text = self.take_queued(id)?;
        if self.turn.is_some() {
            self.stop(clock)?;
        }
        self.start(text, clock.now, clock);
        Ok(())
    }

    /// The step that runs, as it is seen now.
    fn partial(&self, clock: Clock) -> Option<ItemContent> {
        let turn = self.turn.as_ref()?;
        let elapsed = clock.now.saturating_sub(turn.step_started);
        match turn.steps.front()? {
            Step::Text(text) => {
                let count = elapsed.as_nanos() / CHARACTER.as_nanos();
                let count = usize::try_from(count).unwrap_or(usize::MAX);
                let shown: String = text.chars().take(count).collect();
                (!shown.is_empty()).then_some(ItemContent::Assistant(shown))
            }
            Step::Tool(tool) => Some(ItemContent::Tool(ToolUse {
                state: ToolState::Running,
                output: None,
                edit: None,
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
        let used = 18_000 + 3_500 * self.done.len() as u64;
        domain::Chat {
            options: self.options.clone(),
            models: Arc::new(models()),
            context: Some(ContextUse {
                used: used.min(CONTEXT_MAX),
                max: Some(CONTEXT_MAX),
                parts: vec![
                    ("System tools".into(), 14_000),
                    ("Messages".into(), used - 18_000),
                    ("Memory files".into(), 4_000),
                ],
            }),
            requests: asked
                .map(|tool| Request {
                    id: self.request_id(),
                    asker: None,
                    kind: RequestKind::Permission(Permission {
                        tool: tool.name.clone(),
                        purpose: Some("Check that the chat still works".into()),
                        input: tool.input.clone(),
                        patch: None,
                        cwd: cwd.to_path_buf(),
                        warnings: Vec::new(),
                        grants: vec![Grant {
                            what: format!("{}: {}", tool.name, tool.input),
                            place: "in .claude/settings.local.json of the workspace"
                                .into(),
                        }],
                        needs_care: false,
                    }),
                })
                .into_iter()
                .collect(),
            queue: self.queue.clone(),
            claude: ClaudeState::Ready,
            note: None,
        }
    }
}

fn models() -> Vec<Model> {
    let model = |value: &str, name: &str, description: &str| Model {
        value: value.into(),
        name: name.into(),
        description: description.into(),
        efforts: ["low", "medium", "high", "max"].map(String::from).into(),
        has_auto: true,
    };
    vec![
        model(Model::DEFAULT, "Default (recommended)", "Now Opus 5.6"),
        model("fable", "Fable", "Fable 5.2, for your toughest challenges"),
        model(
            "opus",
            "Opus",
            "Opus 5.6, for complex work and everyday tasks",
        ),
        model("sonnet", "Sonnet", "Sonnet 5.6, for simpler tasks"),
        Model {
            efforts: Vec::new(),
            has_auto: false,
            ..model("haiku", "Haiku", "Haiku 5.5, the fastest for quick answers")
        },
    ]
}
