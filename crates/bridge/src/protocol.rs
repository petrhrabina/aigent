//! The start of the conversation, and what goes in and comes out of the client.

use std::path::PathBuf;

use jsonrpc::RpcError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    agent, docs,
    method::{Method, methods},
    workflow,
};

/// The version of the protocol this crate speaks.
pub const PROTOCOL_VERSION: u32 = 1;

/// The name and version of a program.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Program {
    pub name: String,
    pub version: String,
}

/// The first request, with which both sides introduce themselves.
///
/// [`Client`](crate::Client) sends it itself. One that is given to it is answered with what the
/// bridge said at its start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Initialize {
    pub protocol_version: u32,
    pub client: Program,
    /// The absolute path of the project.
    pub workspace: PathBuf,
}

/// How the bridge introduces itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Initialized {
    pub protocol_version: u32,
    pub server: Program,
    /// The services offered for the workspace: `agent`, `docs`, `workflow`.
    pub services: Vec<String>,
}

methods! {
    "initialize": Initialize => Initialized,
}

/// What the bridge tells without being asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params")]
pub enum Notification {
    #[serde(rename = "agent/update")]
    AgentUpdate(agent::Update),
    #[serde(rename = "agent/status")]
    AgentStatus(agent::StatusChanged),
    #[serde(rename = "agent/options")]
    AgentOptions(agent::OptionsChanged),
    #[serde(rename = "docs/changed")]
    DocsChanged(docs::Changed),
    #[serde(rename = "workflow/changed")]
    WorkflowChanged(workflow::Changed),
    #[serde(rename = "workflow/taskChanged")]
    WorkflowTaskChanged(workflow::TaskChanged),
    #[serde(rename = "workflow/connection")]
    WorkflowConnection(workflow::Connection),
}

/// What the bridge asks of the user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params")]
pub enum Ask {
    #[serde(rename = "agent/permission")]
    Permission(Box<agent::Permission>),
    #[serde(rename = "agent/question")]
    Question(agent::Question),
}

/// A request on its way to the bridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// Chosen by who asks, the [`Event::Response`] has it.
    pub id: u64,
    pub method: String,
    pub params: Value,
}

impl Request {
    /// The request with the parameters `params`.
    pub fn new<M: Method>(id: u64, params: &M) -> Result<Self, serde_json::Error> {
        Ok(Self {
            id,
            method: M::NAME.to_string(),
            params: serde_json::to_value(params)?,
        })
    }
}

/// Something that happened, in the order it did: what the bridge told before an answer comes
/// before the answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// The answer to a request. Each gets exactly one, also when the bridge cannot be started
    /// or ends first.
    Response {
        id: u64,
        result: Result<Value, RpcError>,
    },
    Notification(Box<Notification>),
    /// The bridge asks. [`Client::answer`](crate::Client::answer) with the same `id` answers;
    /// it may take as long as it needs. The ids are never used twice, also not after the bridge
    /// was started again.
    Asked {
        id: u64,
        question: Ask,
    },
    /// The bridge does not need the answer to `id` any more.
    Withdrawn {
        id: u64,
    },
    /// The bridge has ended and nobody asked it to; `message` is for the user. What it asked is
    /// withdrawn with that. The next request starts it again.
    Exited {
        message: String,
    },
}
