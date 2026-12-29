//! Threads and the rule that says where each is shown.

use std::path::PathBuf;
use std::time::SystemTime;

use crate::{ProfileId, ProjectId, ThreadId, ToolCall, Worktree, WorktreeId};

#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub id: ThreadId,
    pub profile: ProfileId,
    pub title: String,
    /// The folder the thread runs in.
    pub cwd: PathBuf,
    /// The link the application keeps, for threads of a project outside of its worktrees.
    pub project: Option<ProjectId>,
    pub status: ThreadStatus,
    /// When it was made. The tabs are in this order, the last message does not change it.
    pub created: SystemTime,
    pub modified: SystemTime,
    pub archived: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ThreadStatus {
    Idle,
    Working,
    /// Waits for an answer of the user.
    Waiting,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThreadDetail {
    pub thread: Thread,
    pub messages: Vec<Message>,
    /// `None` when the thread can only be read.
    pub chat: Option<Chat>,
}

/// What Claude knows about the conversation besides its messages.
#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    pub options: ChatOptions,
    pub context: ContextUse,
    /// What Claude asks about, it does not go on until it gets an answer.
    pub request: Option<PermissionRequest>,
    /// The messages written meanwhile, they are sent when the answer is finished.
    pub queue: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChatOptions {
    pub mode: Mode,
    pub model: Model,
    pub effort: Effort,
}

/// How full the context window is, in tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContextUse {
    pub used: u64,
    pub max: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PermissionRequest {
    pub command: String,
    pub cwd: PathBuf,
}

/// A choice from a fixed list. TS: `const MODES = { auto: "Auto", plan: "Plan" } as const`.
macro_rules! choices {
    ($($(#[$doc:meta])* $name:ident { $($(#[$variant_doc:meta])* $variant:ident = $label:literal),* $(,)? })*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub enum $name { $($(#[$variant_doc])* $variant),* }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant),*];

            pub fn name(self) -> &'static str {
                match self { $(Self::$variant => $label),* }
            }
        }
    )*};
}

choices! {
    /// What Claude may do without asking.
    Mode {
        /// Asks about each change and command.
        Manual = "Manual",
        /// Only reads and proposes a plan.
        Plan = "Plan",
        Auto = "Auto",
    }
    Model {
        Fable = "Fable 5.2",
        Opus = "Opus 5.6",
        Sonnet = "Sonnet 5.6",
        Haiku = "Haiku 5.5",
    }
    Effort {
        Low = "Low",
        Medium = "Medium",
        High = "High",
        Max = "Max",
    }
}

impl Default for ChatOptions {
    fn default() -> Self {
        Self {
            mode: Mode::Auto,
            model: Model::Opus,
            effort: Effort::Medium,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub time: SystemTime,
    pub content: MessageContent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MessageContent {
    User(String),
    Assistant(String),
    Tool(ToolCall),
    Error(String),
    /// The user stopped the answer.
    Stopped,
}

/// Where a thread is shown, always in exactly one place.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// Belongs to no project.
    Workspace,
    /// Belongs to a project, but runs outside of its worktrees.
    Project(ProjectId),
    Worktree(ProjectId, WorktreeId),
}

impl Place {
    pub fn project(&self) -> Option<&ProjectId> {
        match self {
            Self::Workspace => None,
            Self::Project(project) | Self::Worktree(project, _) => Some(project),
        }
    }
}

/// `cwd` decides. The link to a project is used only when the folder belongs to no worktree.
pub fn place(thread: &Thread, worktrees: &[Worktree]) -> Place {
    let worktree = worktrees.iter().find(|worktree| worktree.cwd == thread.cwd);
    match (worktree, &thread.project) {
        (Some(worktree), _) => {
            Place::Worktree(worktree.project.clone(), worktree.id.clone())
        }
        (None, Some(project)) => Place::Project(project.clone()),
        (None, None) => Place::Workspace,
    }
}

/// The main thread of a worktree. The application makes only one, but the disk can have more of
/// them, and then the main one is the last used.
pub fn main_thread<'a>(
    worktree: &Worktree,
    threads: impl IntoIterator<Item = &'a Thread>,
) -> Option<&'a Thread> {
    threads
        .into_iter()
        .filter(|thread| thread.cwd == worktree.cwd && !thread.archived)
        .max_by_key(|thread| thread.modified)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_decides_and_the_link_is_only_a_fallback() {
        let project = ProjectId::new("invoices");
        let worktree = Worktree {
            id: WorktreeId::new("invoices-1"),
            project: project.clone(),
            name: "invoices-1".into(),
            branch: "invoices".into(),
            cwd: "/shop-invoices".into(),
            missing: false,
        };
        let thread = |cwd: &str, project: Option<&str>| Thread {
            id: ThreadId::new("1"),
            profile: ProfileId::new("main"),
            title: "Thread".into(),
            cwd: cwd.into(),
            project: project.map(ProjectId::new),
            status: ThreadStatus::Idle,
            created: SystemTime::UNIX_EPOCH,
            modified: SystemTime::UNIX_EPOCH,
            archived: false,
        };
        let worktrees = [worktree.clone()];
        let in_worktree = Place::Worktree(project.clone(), worktree.id.clone());

        assert_eq!(place(&thread("/shop", None), &worktrees), Place::Workspace);
        assert_eq!(
            place(&thread("/shop", Some("invoices")), &worktrees),
            Place::Project(project)
        );
        assert_eq!(
            place(&thread("/shop-invoices", None), &worktrees),
            in_worktree
        );
        // A thread in the worktree of another project belongs where it runs.
        assert_eq!(
            place(&thread("/shop-invoices", Some("other")), &worktrees),
            in_worktree
        );

        // The main one is the last that is not archived, never a thread of another folder.
        let mut threads = [
            thread("/shop-invoices", None),
            thread("/shop-invoices", None),
            thread("/shop", None),
        ];
        threads[1].modified += std::time::Duration::from_secs(1);
        threads[2].modified += std::time::Duration::from_secs(2);
        assert_eq!(main_thread(&worktree, &threads), Some(&threads[1]));
        threads[1].archived = true;
        assert_eq!(main_thread(&worktree, &threads), Some(&threads[0]));
    }
}
