//! The model of the application and the interface through which it reads and changes all data. It
//! does not depend on GPUI.
//!
//! A workspace is a codebase. A project is a long-lived context of work in it and does not end. A
//! worktree is a place where the project is worked on, it comes and goes.

mod backend;
mod chat;
mod code;
mod document;
mod error;
mod event;
mod git;
mod page;
mod server;
mod terminal;
mod thread;
mod transcript;
mod workflow;
mod workspace;

pub use backend::{
    Backend, ConfigurationFile, Feature, Listing, NewProject, NewRun, NewThread,
    NewWorktree,
};
pub use chat::{
    Chat, ChatOption, ChatOptions, Choice, ClaudeState, ContextUse, Decision, Grant,
    Mode, Model, Permission, Question, Queue, Queued, Request, RequestKind,
    begins_anew,
};
pub use code::{
    FileMatches, LineMatch, SearchEnd, SearchId, SearchQuery, Severity, TaskInfo,
    parse_taskfile,
};
pub use document::{
    Answer, CodeDiagnostic, CopyEnded, CopyError, DocumentCopy, DocumentEdit,
    DocumentOrigin, DocumentText, FileDiagnostics, OnDisk, OpenedDocument, Saved,
    Utf16Position,
};
pub use error::{BackendError, ErrorKind, Result};
pub use event::{BackendEvent, EventSender, ServerWork};
pub use git::{
    Change, ChangeKind, GitStatus, LeftOut, LineChange, LineCounts, Operation,
    Patch, PatchFile, Staged,
};
pub use page::{Cell, PageBlock, PageContent, PageProblem, Rows};
pub use server::{
    Abilities, ActionSteps, Asked, CodeAction, Coloured, Completion, Completions,
    Definition, EditOfFile, FilesEdit, Highlight, Hint, Hover, Indent,
    LanguageServers, Parameter, ParameterLabel, Relation, RenameTarget, ServerItem,
    Signature, Signatures, Symbol, TextChange,
};
pub use terminal::{
    NewTerminal, OpenedTerminal, TerminalOutput, TerminalProcess, TerminalSize,
};
pub use thread::{Place, Thread, ThreadDetail, ThreadStatus, main_thread, place};
pub use transcript::{
    EditTexts, FileEdit, Item, ItemContent, Outcome, Subagent, ToolState, ToolUse,
    TurnEnd,
};
pub use workflow::{
    Agent, BrickInfo, BusyRun, Call, Joint, Run, SchemaInfo, State, Step, StepRun,
    Tokens, Tool, ToolCall, Trial, Workflow, WorkflowProblem,
};
pub use workspace::{
    ContextPage, FileEntry, LostFile, Page, PageScope, Profile, Project, Workspace,
    Worktree, WorktreeLoss, checked_name, folder_name,
};

/// An id is a text in a type of its own, so that the id of a project cannot be mistaken for that of
/// a thread. TS: `type ProjectId = string & { __brand: "ProjectId" }`.
macro_rules! ids {
    ($($name:ident),*) => {$(
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            pub fn new(id: impl Into<String>) -> Self {
                Self(id.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    )*};
}

ids!(
    WorkspaceId,
    ProfileId,
    ProjectId,
    WorktreeId,
    ThreadId,
    ItemId,
    WorkflowId,
    RunId,
    TerminalId
);
