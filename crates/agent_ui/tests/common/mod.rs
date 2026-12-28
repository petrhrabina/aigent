//! A panel model whose requests are recorded, and answered by the test.

#![allow(dead_code)]

pub mod live;

use std::{cell::RefCell, collections::HashMap, path::PathBuf, rc::Rc};

use agent_ui::{AgentStore, Answered, Draft, ThreadBackend};
use bridge::{Event, Method, Notification, RpcError, agent};
use floem::reactive::{RwSignal, SignalGet};
use serde_json::{Value, json};

pub const CWD: &str = "/work/project";
pub const THREAD: &str = "s1";

/// Keeps what the panel sends until the test answers it.
#[derive(Default)]
pub struct Recorder {
    requests: RefCell<Vec<(&'static str, Value, Answered)>>,
    answers: RefCell<Vec<(u64, Value)>>,
    /// The accounts the bridge has. They are told at once, and so is what is used of one.
    pub profiles: RefCell<Vec<&'static str>>,
    /// The windows of every account; `None` is a bridge that has no quotas.
    pub windows: RefCell<Option<Vec<agent::UsageWindow>>>,
    /// The accounts whose use was asked for.
    pub used: RefCell<Vec<Option<String>>>,
    /// Whether there is a bridge; without the signal there is.
    pub set_up: RefCell<Option<RwSignal<bool>>>,
}

impl ThreadBackend for Recorder {
    fn is_set_up(&self) -> bool {
        self.set_up.borrow().is_none_or(|set_up| set_up.get())
    }

    fn request(&self, method: &'static str, params: Value, done: Answered) {
        let not_found = || RpcError::new(RpcError::METHOD_NOT_FOUND, "not there");
        match method {
            agent::Profiles::NAME => {
                let profiles = self.profiles.borrow();
                let list = profiles.iter().map(|id| agent::Profile {
                    id: id.to_string(),
                    name: format!("Claude {id}"),
                });
                return done(match profiles.first() {
                    Some(default) => Ok(json!(agent::ProfileList {
                        default: default.to_string(),
                        profiles: list.collect(),
                    })),
                    None => Err(not_found()),
                });
            }
            agent::Usage::NAME => {
                let usage: agent::Usage = serde_json::from_value(params).unwrap();
                self.used.borrow_mut().push(usage.profile);
                let windows = self.windows.borrow().clone().ok_or_else(not_found);
                return done(
                    windows.map(|windows| json!(agent::UsageWindows { windows })),
                );
            }
            _ => {}
        }
        self.requests.borrow_mut().push((method, params, done));
    }

    fn answer(&self, id: u64, answer: Value) {
        self.answers.borrow_mut().push((id, answer));
    }
}

impl Recorder {
    /// The names of the requests that were not answered yet.
    pub fn waiting(&self) -> Vec<&'static str> {
        self.requests.borrow().iter().map(|of| of.0).collect()
    }

    /// Takes the oldest request `M` that was not answered.
    pub fn take<M: Method>(&self) -> (M, Answered) {
        let mut requests = self.requests.borrow_mut();
        let at = requests.iter().position(|(method, ..)| *method == M::NAME);
        let at = at.unwrap_or_else(|| {
            panic!("nobody asked for `{}`", M::NAME);
        });
        let (_, params, done) = requests.remove(at);
        (serde_json::from_value(params).unwrap(), done)
    }

    /// Answers the oldest request `M` and returns it.
    pub fn reply<M: Method>(&self, result: Result<M::Result, RpcError>) -> M {
        let (request, done) = self.take::<M>();
        done(result.map(|result| json!(result)));
        request
    }

    /// The answers to what was asked since the last call.
    pub fn answers(&self) -> Vec<(u64, Value)> {
        std::mem::take(&mut self.answers.borrow_mut())
    }
}

/// Keeps what the panel gives it.
#[derive(Debug, Default)]
pub struct Store {
    pub profile: RefCell<Option<String>>,
    pub drafts: RefCell<HashMap<Option<String>, Draft>>,
}

impl AgentStore for Store {
    fn profile(&self) -> Option<String> {
        self.profile.borrow().clone()
    }

    fn save_profile(&self, id: &str) {
        *self.profile.borrow_mut() = Some(id.to_string());
    }

    fn draft(&self, thread: Option<&str>) -> Draft {
        let drafts = self.drafts.borrow();
        let draft = drafts.get(&thread.map(str::to_string));
        draft.cloned().unwrap_or_default()
    }

    fn save_draft(&self, thread: Option<&str>, draft: Draft) {
        let thread = thread.map(str::to_string);
        self.drafts.borrow_mut().insert(thread, draft);
    }
}

pub fn recorder() -> Rc<Recorder> {
    Rc::default()
}

pub fn options() -> agent::Options {
    let choice = |id: &str, name: &str| agent::Choice {
        id: id.to_string(),
        name: name.to_string(),
        description: None,
    };
    agent::Options {
        models: vec![choice("opus", "Opus")],
        model: "opus".to_string(),
        efforts: vec![choice("high", "High")],
        effort: Some("high".to_string()),
        modes: vec![choice("default", "Ask"), choice("plan", "Plan")],
        mode: "default".to_string(),
        commands: Vec::new(),
    }
}

/// Two of everything, and commands.
pub fn many_options() -> agent::Options {
    let choice = |id: &str, name: &str, description: Option<&str>| agent::Choice {
        id: id.to_string(),
        name: name.to_string(),
        description: description.map(str::to_string),
    };
    agent::Options {
        models: vec![
            choice("opus", "Opus", Some("The most capable model")),
            choice("haiku", "Haiku", None),
        ],
        efforts: vec![choice("low", "Low", None), choice("high", "High", None)],
        ..options()
    }
}

pub fn opened_with(thread: &str, options: agent::Options) -> agent::Opened {
    agent::Opened {
        thread: thread.into(),
        options: Some(options),
    }
}

pub fn opened(thread: &str) -> agent::Opened {
    agent::Opened {
        thread: thread.into(),
        options: Some(options()),
    }
}

pub fn finished(reason: &str) -> bridge::session::PromptResponse {
    bridge::session::PromptResponse {
        stop_reason: reason.into(),
        usage: None,
    }
}

pub fn connection_closed() -> RpcError {
    RpcError::new(RpcError::CONNECTION_CLOSED, "the bridge has ended")
}

/// The notification or question `method` as the bridge sends it.
pub fn told(method: &str, params: Value) -> Event {
    let message = json!({"method": method, "params": params});
    let notification: Notification = serde_json::from_value(message).unwrap();
    Event::Notification(Box::new(notification))
}

pub fn update(thread: &str, update: Value) -> Event {
    told("agent/update", json!({"thread": thread, "update": update}))
}

pub fn update_in(thread: &str, parent: &str, update: Value) -> Event {
    told(
        "agent/update",
        json!({"thread": thread, "update": update, "parent": parent}),
    )
}

pub fn status(thread: &str, status: &str, title: Option<&str>) -> Event {
    let mut params = json!({
        "thread": thread, "cwd": CWD, "status": status,
        "updatedAt": "2026-07-01T09:30:00.000Z",
    });
    if let Some(title) = title {
        params["title"] = json!(title);
    }
    told("agent/status", params)
}

pub fn chunk(kind: &str, text: &str) -> Value {
    json!({
        "sessionUpdate": kind, "content": {"type": "text", "text": text},
    })
}

pub fn message(text: &str) -> Value {
    chunk("agent_message_chunk", text)
}

pub fn said_by_user(id: &str, text: &str) -> Value {
    let mut chunk = chunk("user_message_chunk", text);
    chunk["_meta"] = json!({"messageId": id});
    chunk
}

pub fn asked(id: u64, method: &str, params: Value) -> Event {
    let question =
        serde_json::from_value(json!({"method": method, "params": params}));
    Event::Asked {
        id,
        question: question.unwrap(),
    }
}

/// The permission `id` for the tool call `call` of the thread, maybe in a subagent.
pub fn permission(id: u64, thread: &str, call: &str, parent: Option<&str>) -> Event {
    let mut params = json!({
        "thread": thread,
        "toolCall": {"toolCallId": call, "title": "Run rm", "kind": "execute"},
        "options": [
            {"optionId": "allow", "name": "Yes", "kind": "allow_once"},
            {"optionId": "allow_always", "name": "Always", "kind": "allow_always"},
            {"optionId": "reject", "name": "No", "kind": "reject_once"},
        ],
    });
    if let Some(parent) = parent {
        params["parent"] = json!(parent);
    }
    asked(id, "agent/permission", params)
}

/// Two questions: one answer to the first, more to the second.
pub fn questions(id: u64, thread: &str) -> Event {
    asked(
        id,
        "agent/question",
        json!({"thread": thread, "questions": [
            {
                "question": "Which currency?", "header": "Currency",
                "options": [{"label": "CZK"}, {"label": "EUR", "description": "Euro"}],
            },
            {
                "question": "Which shops?", "header": "Shops", "multiSelect": true,
                "options": [{"label": "Praha"}, {"label": "Brno"}, {"label": "Plzeň"}],
            },
        ]}),
    )
}

pub fn listed(id: &str, title: &str, time: &str) -> agent::Thread {
    agent::Thread {
        id: id.into(),
        title: title.to_string(),
        cwd: PathBuf::from(CWD),
        updated_at: time.to_string(),
        status: agent::ThreadStatus::Idle,
        profile: None,
    }
}
