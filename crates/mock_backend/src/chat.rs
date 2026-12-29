//! A simulation of a conversation. Claude does not run, the answer has steps given in advance, and
//! what of it is already seen is counted from the time.

use std::collections::VecDeque;
use std::time::{Duration, SystemTime};

use domain::{
    BackendError, ChatOptions, ContextUse, Message, MessageContent, Mode, Result,
    ThreadStatus, Tool, ToolCall,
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
    /// Only finished messages, `messages` adds the one that is being written.
    done: Vec<Message>,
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
            Self::Tool(tool) => tool.elapsed,
            Self::Fail(_) => Duration::ZERO,
        }
    }
}

impl Turn {
    /// A tool Claude has to ask about. Reading needs no permission.
    fn asks(&self, mode: Mode) -> Option<&ToolCall> {
        match self.steps.front() {
            Some(Step::Tool(tool))
                if mode == Mode::Manual
                    && !self.is_allowed
                    && matches!(tool.tool, Tool::Bash | Tool::Other) =>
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
        let (messages, rest) = conversation::seeded(title, status);
        let count = messages.len();
        let mut chat = Self::empty();
        chat.done = messages
            .into_iter()
            .enumerate()
            .map(|(ix, content)| Message {
                time: modified - Duration::from_secs(20) * (count - 1 - ix) as u32,
                content,
            })
            .collect();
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

    /// The start of the first line of the first message.
    pub fn title(&self) -> Option<String> {
        self.done.iter().find_map(|message| match &message.content {
            MessageContent::User(text) => {
                let line = text.lines().next()?;
                Some(line.chars().take(TITLE_LENGTH).collect())
            }
            _ => None,
        })
    }

    pub fn status(&self) -> ThreadStatus {
        match (&self.turn, self.done.last()) {
            (Some(turn), _) if turn.asks(self.options.mode).is_some() => {
                ThreadStatus::Waiting
            }
            (Some(_), _) => ThreadStatus::Working,
            (None, Some(last))
                if matches!(last.content, MessageContent::Error(_)) =>
            {
                ThreadStatus::Failed
            }
            (None, _) => ThreadStatus::Idle,
        }
    }

    pub fn modified(&self) -> Option<SystemTime> {
        self.done.last().map(|message| message.time)
    }

    /// Finishes the steps whose time has come, and after an answer begins the next message of the
    /// queue.
    pub fn advance(&mut self, clock: Clock) {
        while let Some(turn) = &mut self.turn {
            let Some(step) = turn.steps.front() else {
                let ended = turn.step_started;
                self.turn = None;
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

            let content = match step.clone() {
                Step::Think(_) => None,
                Step::Text(text) => Some(MessageContent::Assistant(text)),
                Step::Tool(mut tool) => {
                    tool.start = turn.step_started.saturating_sub(turn.started);
                    Some(MessageContent::Tool(tool))
                }
                Step::Fail(error) => Some(MessageContent::Error(error.into())),
            };
            turn.steps.pop_front();
            turn.step_started = end;
            turn.is_allowed = false;
            let has_failed = matches!(content, Some(MessageContent::Error(_)));
            self.done.extend(content.map(|content| Message {
                time: clock.time(end),
                content,
            }));
            // After an error the queue waits for the user.
            if has_failed {
                self.turn = None;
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
        self.done.push(Message {
            time: clock.time(at),
            content: MessageContent::User(text),
        });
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
        if self.turn.take().is_none() {
            return Err(BackendError::refused("The thread has already finished"));
        }
        let time = clock.time(clock.now);
        self.done.extend(partial.map(|mut content| {
            if let MessageContent::Tool(tool) = &mut content {
                tool.output = Some("Stopped before it ended".into());
                tool.is_error = true;
            }
            Message { time, content }
        }));
        self.done.push(Message {
            time,
            content: MessageContent::Stopped,
        });
        Ok(())
    }

    pub fn answer(&mut self, is_allowed: bool, clock: Clock) -> Result<()> {
        let mode = self.options.mode;
        let Some((turn, mut tool)) = self
            .turn
            .as_mut()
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
        tool.start = clock.now.saturating_sub(turn.started);
        tool.elapsed = Duration::ZERO;
        tool.output = Some("Rejected by the user".into());
        tool.is_error = true;
        self.done.push(Message {
            time: clock.time(clock.now),
            content: MessageContent::Tool(tool),
        });
        Ok(())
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
    fn partial(&self, clock: Clock) -> Option<MessageContent> {
        let turn = self.turn.as_ref()?;
        let elapsed = clock.now.saturating_sub(turn.step_started);
        match turn.steps.front()? {
            Step::Text(text) => {
                let count = elapsed.div_duration_f64(CHARACTER) as usize;
                let shown: String = text.chars().take(count).collect();
                (!shown.is_empty()).then_some(MessageContent::Assistant(shown))
            }
            Step::Tool(tool) => Some(MessageContent::Tool(ToolCall {
                output: None,
                start: turn.step_started.saturating_sub(turn.started),
                // Whole seconds, or the message would change at each read.
                elapsed: match turn.asks(self.options.mode) {
                    Some(_) => Duration::ZERO,
                    None => Duration::from_secs(elapsed.as_secs()),
                },
                ..tool.clone()
            })),
            Step::Think(_) | Step::Fail(_) => None,
        }
    }

    pub fn messages(&self, clock: Clock) -> Vec<Message> {
        let mut messages = self.done.clone();
        if let (Some(content), Some(turn)) = (self.partial(clock), &self.turn) {
            messages.push(Message {
                time: clock.time(turn.step_started),
                content,
            });
        }
        messages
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
                command: tool.input.clone(),
                cwd: cwd.to_path_buf(),
            }),
            queue: self.queue.clone(),
        }
    }
}
