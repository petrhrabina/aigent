//! What one steers the Claude of a thread by: the answers to what it asks, the choices of how it works, and
//! the messages that wait until it finishes.

use std::path::PathBuf;
use std::sync::Arc;

use git::Patch;

use crate::Error;

/// What Claude knows about the conversation besides its items.
#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    /// How Claude works.
    pub options: ChatOptions,
    /// The models one can choose, as Claude has said the last time it started. Empty before the first time.
    pub models: Arc<Vec<Model>>,
    /// `None` until Claude has answered something.
    pub context: Option<ContextUse>,
    /// What Claude asks about, it does not go on until it gets an answer. The first one is to be answered,
    /// subagents can ask meanwhile, so the others wait for it.
    pub requests: Vec<Request>,
    /// What waits until it finishes.
    pub queue: Queue,
    /// How it is with the Claude itself.
    pub claude: ClaudeState,
    /// What was decided without the user, who should know of it. The next message takes it away.
    pub note: Option<String>,
}

/// How it is with the Claude of a thread. Reading a thread does not need it.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum ClaudeState {
    /// It does not run, a message starts it.
    #[default]
    Off,
    /// A message can be written meanwhile.
    Starting,
    /// It runs.
    Ready,
    /// It runs and is kept by something that can pass, such as no network. In words for the user.
    Held(String),
    /// It did not start.
    Failed(Error),
}

/// How Claude works in a thread. Without a choice it does as its own settings say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatOptions {
    /// When it asks.
    pub mode: Mode,
    /// [`Model::value`].
    pub model: Option<String>,
    /// One of [`Model::efforts`].
    pub effort: Option<String>,
}

/// One change of [`ChatOptions`]. The others can change by themselves meanwhile, so they are not sent with
/// it.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatOption {
    /// When it asks.
    Mode(Mode),
    /// [`Model::value`], `None` is that of the settings.
    Model(Option<String>),
    /// One of [`Model::efforts`], `None` is that of the model.
    Effort(Option<String>),
}

/// When Claude asks before it changes a file or runs a command.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Before edits and commands.
    #[default]
    Ask,
    /// Only before commands.
    AcceptEdits,
    /// It only reads and proposes a plan.
    Plan,
    /// Another model decides in place of the user.
    Auto,
    /// What the settings do not allow is refused by itself.
    DontAsk,
    /// It never asks. The window does not offer it, only the settings of Claude Code can choose it.
    Bypass,
}

impl Mode {
    /// Those that can be chosen. [`Self::Auto`] only with a [`Model`] that has it.
    pub const OFFERED: [Self; 5] = [
        Self::Ask,
        Self::AcceptEdits,
        Self::Plan,
        Self::Auto,
        Self::DontAsk,
    ];

    /// For the user.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Ask => "Ask",
            Self::AcceptEdits => "Accept edits",
            Self::Plan => "Plan",
            Self::Auto => "Auto",
            Self::DontAsk => "Don't ask",
            Self::Bypass => "No questions at all",
        }
    }

    /// What it does, for the user.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::Ask => "Asks before edits and commands",
            Self::AcceptEdits => {
                "Changes files without asking, asks before commands"
            }
            Self::Plan => "Only reads, and proposes a plan",
            Self::Auto => {
                "Another model decides in your place, and asks when it is not sure"
            }
            Self::DontAsk => {
                "Does only what the settings of Claude Code allow, refuses the rest by itself"
            }
            Self::Bypass => "Changes files and runs any command without asking",
        }
    }

    /// Whether Claude can change files or run commands that nobody has allowed.
    #[must_use]
    pub fn is_free(self) -> bool {
        matches!(self, Self::AcceptEdits | Self::Auto | Self::Bypass)
    }
}

/// A model one can choose.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    /// What Claude knows it by. [`Model::DEFAULT`] is the one that Claude chooses by itself.
    pub value: String,
    /// For the user.
    pub name: String,
    /// What it is good for, in the words of Claude Code.
    pub description: String,
    /// How much it can think, the least first. Empty when that cannot be chosen.
    pub efforts: Vec<String>,
    /// Whether it works in [`Mode::Auto`].
    pub has_auto: bool,
}

impl Model {
    /// [`Self::value`] of the one that Claude chooses by itself.
    pub const DEFAULT: &str = "default";
}

/// How full the context window is, in tokens.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContextUse {
    /// By the last answer.
    pub used: u64,
    /// `None` while only the conversation is read and Claude does not run.
    pub max: Option<u64>,
    /// What takes the space, with a name for the user.
    pub parts: Vec<(String, u64)>,
}

/// Something that Claude waits for.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    /// The answer has to name it. Another request can take its place just as the user decides.
    pub id: String,
    /// The task of the subagent that asks, `None` is the Claude of the thread itself.
    pub asker: Option<String>,
    /// What it asks for.
    pub kind: RequestKind,
}

/// What Claude can wait for.
#[derive(Clone, Debug, PartialEq)]
pub enum RequestKind {
    /// It wants to use a tool.
    Permission(Permission),
    /// Claude lets the user choose.
    Questions(Vec<Question>),
    /// The plan in Markdown, with a yes Claude begins to work by it.
    Plan(String),
}

/// Whether Claude may use a tool.
#[derive(Clone, Debug, PartialEq)]
pub struct Permission {
    /// The tool as Claude knows it, such as `Bash`.
    pub tool: String,
    /// What it is for, in the words of Claude.
    pub purpose: Option<String>,
    /// All that it would do: the command, the file and what changes in it.
    pub input: String,
    /// The same as a patch with a few lines around, when it is an edit of a file that is not too long.
    pub patch: Option<Patch>,
    /// Where it would work.
    pub cwd: PathBuf,
    /// What makes it more than it seems, such as a file outside of the workspace.
    pub warnings: Vec<String>,
    /// What would not be asked about any more after [`Decision::AllowAlways`]. Empty when that is not
    /// possible.
    pub grants: Vec<Grant>,
    /// It must not be allowed by a single key.
    pub needs_care: bool,
}

/// Something that Claude may do from now on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    /// In words for the user.
    pub what: String,
    /// Where it is written, or how long it holds.
    pub place: String,
}

/// One question with its choices.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    /// The question itself.
    pub text: String,
    /// What it is about, in a word or two.
    pub header: String,
    /// What can be chosen, the user can write another answer too.
    pub choices: Vec<Choice>,
    /// More of the choices can hold at once.
    pub is_multiple: bool,
}

/// One answer that Claude offers.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    /// By this it is answered.
    pub label: String,
    /// What it means.
    pub description: String,
    /// What it would look like, a plain text such as a piece of code.
    pub preview: Option<String>,
}

/// The answer to a [`Request`].
#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    /// This once.
    Allow,
    /// With all of [`Permission::grants`].
    AllowAlways,
    /// Claude reads why, an empty text says only no.
    Deny(String),
    /// The labels of the choices or the words of the user, for each of the questions in their order. An
    /// empty one was left without an answer.
    Answers(Vec<Vec<String>>),
}

/// The messages written while Claude works, they are sent one by one after its answers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Queue {
    /// In the order in which they are sent.
    pub messages: Vec<Queued>,
    /// Why they wait for the user instead, such as after an error.
    pub held: Option<String>,
}

/// A message that waits.
#[derive(Clone, Debug, PartialEq)]
pub struct Queued {
    /// Stays the same while the others are sent.
    pub id: u64,
    /// As it was written.
    pub text: String,
}

/// Whether the message is a command of Claude Code that begins another conversation. A thread is one
/// conversation, so a new thread takes its place.
#[must_use]
pub fn begins_anew(message: &str) -> bool {
    let command = message.split_whitespace().next();
    matches!(command, Some("/clear" | "/reset" | "/new"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_command_begins_anew() {
        for (message, expected) in [
            ("/clear", true),
            (" /new idea\n", true),
            ("/cleared", false),
            ("what does /clear do?", false),
            ("", false),
        ] {
            assert_eq!(begins_anew(message), expected, "{message}");
        }
    }
}
