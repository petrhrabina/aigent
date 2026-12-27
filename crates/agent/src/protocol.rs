//! The seam between the panel and whatever owns the agent connection.
//!
//! The panel never spawns a process and never holds an `acp::Client`. It
//! sends [`AgentRequest`]s through an [`AgentBackend`] and is told what
//! happened with [`AgentEvent`]s given to
//! `agent_ui::AgentPanelData::handle_event`.
//!
//! Both enums are `Clone + Serialize + Deserialize`, so an editor can carry
//! them over its own RPC unchanged: the UI process forwards every
//! [`AgentRequest`] to the process that owns the agent, which executes it
//! (see [`LocalBackend`](crate::LocalBackend) for a complete implementation)
//! and sends [`AgentEvent`]s back in the order they were produced.

use std::path::PathBuf;

use acp::{
    AgentCommand, ContentBlock, PermissionOutcome, PermissionRequestId, SessionId,
    SessionModeState,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Parameters for starting the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentStart {
    /// Working directory of the sessions; must be absolute.
    pub cwd: PathBuf,
    /// The program to run as the agent, with its arguments and environment.
    /// `None` runs the command the owner of the connection was made with.
    /// A command without a working directory runs in `cwd`.
    #[serde(default)]
    pub command: Option<AgentCommand>,
}

impl AgentStart {
    /// Start parameters for sessions that work in `cwd`, with the command
    /// of the owner of the connection.
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self {
            cwd: cwd.into(),
            command: None,
        }
    }

    /// The same parameters with `command` as the program to run.
    pub fn with_command(mut self, command: AgentCommand) -> Self {
        self.command = Some(command);
        self
    }
}

/// A command from the panel to the owner of the agent connection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AgentRequest {
    /// Start the agent, initialize the connection and create the first
    /// session. Answered by [`AgentEvent::Started`] followed by
    /// [`AgentEvent::SessionCreated`], or by [`AgentEvent::StartFailed`].
    /// An agent that is already running is stopped first.
    Start(AgentStart),
    /// Create another session on the running connection. Answered by
    /// [`AgentEvent::SessionCreated`] or [`AgentEvent::RequestFailed`].
    NewSession,
    /// Send a user message and start a turn. The turn ends with
    /// `acp::Event::PromptFinished`; a prompt that could not be sent at all
    /// is answered by [`AgentEvent::RequestFailed`].
    Prompt {
        /// The session to send the message to.
        session: SessionId,
        /// The user message.
        content: Vec<ContentBlock>,
    },
    /// Ask the agent to stop the running turn of `session`.
    Cancel {
        /// The session whose turn should stop.
        session: SessionId,
    },
    /// Answer a permission request.
    RespondPermission {
        /// The handle from `acp::Event::PermissionRequest`.
        request_id: PermissionRequestId,
        /// The user's decision.
        outcome: PermissionOutcome,
    },
    /// Shut the agent down. Answered by `acp::Event::Exited` with
    /// `expected: true`, also when no agent is running.
    Stop,
}

/// Which request an [`AgentEvent::RequestFailed`] is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FailedRequest {
    /// [`AgentRequest::NewSession`].
    NewSession,
    /// [`AgentRequest::Prompt`]; no turn was started.
    Prompt {
        /// The session of the prompt.
        session: SessionId,
    },
    /// [`AgentRequest::Cancel`].
    Cancel {
        /// The session of the turn.
        session: SessionId,
    },
    /// [`AgentRequest::RespondPermission`].
    RespondPermission {
        /// The request that could not be answered.
        request_id: PermissionRequestId,
    },
}

/// Something the owner of the agent connection reports to the panel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AgentEvent {
    /// The agent process runs and answered `initialize`.
    Started {
        /// Name of the agent (its title when it has one).
        agent_name: String,
        /// The protocol version the agent chose.
        protocol: u16,
    },
    /// A session exists and is now the one the panel talks to.
    SessionCreated {
        /// Identifier of the session.
        session: SessionId,
        /// Modes of the session, if the agent has modes.
        modes: Option<SessionModeState>,
        /// Configuration options of the session as raw protocol objects.
        config_options: Vec<Value>,
    },
    /// The agent could not be started or initialized, or its first session
    /// could not be created. No agent is running afterwards.
    StartFailed {
        /// What went wrong, for the user.
        message: String,
    },
    /// A request other than `Start` could not be carried out.
    RequestFailed {
        /// The request that failed.
        request: FailedRequest,
        /// What went wrong, for the user.
        message: String,
    },
    /// An event of the ACP connection, forwarded unchanged.
    Acp(acp::Event),
}

impl From<acp::Event> for AgentEvent {
    fn from(event: acp::Event) -> Self {
        Self::Acp(event)
    }
}

/// The panel's way to reach the owner of the agent connection.
///
/// Implement [`AgentBackend::send`]; the other methods build the request.
/// Calls must not block: the panel makes them on the UI thread. Any
/// `Fn(AgentRequest)` closure is a backend.
pub trait AgentBackend {
    /// Carries out `request`, or forwards it to the process that can.
    fn send(&self, request: AgentRequest);

    /// [`AgentRequest::Start`].
    fn start(&self, start: AgentStart) {
        self.send(AgentRequest::Start(start));
    }

    /// [`AgentRequest::NewSession`].
    fn new_session(&self) {
        self.send(AgentRequest::NewSession);
    }

    /// [`AgentRequest::Prompt`].
    fn prompt(&self, session: SessionId, content: Vec<ContentBlock>) {
        self.send(AgentRequest::Prompt { session, content });
    }

    /// [`AgentRequest::Cancel`].
    fn cancel(&self, session: SessionId) {
        self.send(AgentRequest::Cancel { session });
    }

    /// [`AgentRequest::RespondPermission`].
    fn respond_permission(
        &self,
        request_id: PermissionRequestId,
        outcome: PermissionOutcome,
    ) {
        self.send(AgentRequest::RespondPermission {
            request_id,
            outcome,
        });
    }

    /// [`AgentRequest::Stop`].
    fn stop(&self) {
        self.send(AgentRequest::Stop);
    }
}

impl<F: Fn(AgentRequest)> AgentBackend for F {
    fn send(&self, request: AgentRequest) {
        self(request)
    }
}
