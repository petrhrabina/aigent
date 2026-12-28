//! The bridge of a window tab: requests of the app to the process that does what Aigent cannot
//! do in Rust, and what that process tells. The proxy owns it, see `docs/bridge-protocol.md`.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fmt,
    path::PathBuf,
    rc::Rc,
};

use agent_ui::{Answered, ThreadBackend};
use bridge::{
    Event, Initialize, Initialized, Method, Notification, PROTOCOL_VERSION, Program,
    Request, RpcError, docs,
};
use common::CommonData;
use floem::reactive::{RwSignal, SignalGet, SignalUpdate, SignalWith};
use language::meta::VERSION;
use serde::Deserialize;
use serde_json::Value;

/// The title of the messages about the bridge.
pub(crate) const TITLE: &str = "Bridge";

/// Takes the answer to a request.
type Done = Box<dyn FnOnce(Result<Value, RpcError>)>;

/// Takes the pages that changed.
type OnDocsChanged = Rc<dyn Fn(docs::Changed)>;

/// Sends requests to the bridge and hands out what comes back.
#[derive(Clone)]
pub struct BridgeData {
    common: Rc<CommonData>,
    last_id: Rc<Cell<u64>>,
    waiting: Rc<RefCell<HashMap<u64, Done>>>,
    /// What the bridge offers, as it said when it was last asked by [`Self::introduce`]; `None`
    /// before that and after it has ended.
    services: RwSignal<Option<Vec<String>>>,
    /// How many times it has ended without being asked to.
    pub(crate) ended: RwSignal<u32>,
    on_docs_changed: Rc<RefCell<Option<OnDocsChanged>>>,
    /// Whether it has said something since it was started.
    runs: Rc<Cell<bool>>,
}

impl fmt::Debug for BridgeData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BridgeData")
            .field("waiting", &self.waiting.borrow().len())
            .finish()
    }
}

impl BridgeData {
    /// The bridge of a window tab. It is started by the first request.
    pub(crate) fn new(common: Rc<CommonData>) -> Self {
        Self {
            services: common.scope.create_rw_signal(None),
            ended: common.scope.create_rw_signal(0),
            common,
            last_id: Rc::default(),
            waiting: Rc::default(),
            on_docs_changed: Rc::default(),
            runs: Rc::default(),
        }
    }

    /// Whether the settings name a program for the bridge. Tracked.
    pub(crate) fn is_set_up(&self) -> bool {
        self.common
            .config
            .with(|config| config.bridge.bridge_command().is_some())
    }

    /// Whether the bridge offers `service`, `None` while that is not known. Tracked.
    pub(crate) fn offers(&self, service: &str) -> Option<bool> {
        self.services.with(|services| {
            let services = services.as_ref()?;
            Some(services.iter().any(|offered| offered == service))
        })
    }

    /// Calls `handler` when pages have changed.
    pub(crate) fn on_docs_changed(&self, handler: impl Fn(docs::Changed) + 'static) {
        *self.on_docs_changed.borrow_mut() = Some(Rc::new(handler));
    }

    /// Whether the process runs, so a request does not have to start it.
    pub(crate) fn runs(&self) -> bool {
        self.runs.get()
    }

    /// Sends a request and calls `done` with the answer. What the bridge told before it
    /// answered has been handled by then. The error is for the user: the bridge refused, is not
    /// set up, could not be started or has ended.
    pub(crate) fn request<M: Method>(
        &self,
        params: &M,
        done: impl FnOnce(Result<M::Result, RpcError>) + 'static,
    ) {
        let params = match serde_json::to_value(params) {
            Ok(params) => params,
            Err(err) => {
                tracing::error!("bridge: `{}` cannot be sent: {err}", M::NAME);
                return done(Err(RpcError::new(
                    RpcError::INVALID_MESSAGE,
                    err.to_string(),
                )));
            }
        };
        self.request_by_name(M::NAME, params, move |result| {
            done(result.and_then(|value| {
                M::Result::deserialize(&value).map_err(|err| {
                    tracing::warn!("bridge: the answer to `{}`: {err}", M::NAME);
                    RpcError::new(
                        RpcError::INVALID_MESSAGE,
                        format!("unexpected answer to `{}`: {err}", M::NAME),
                    )
                })
            }))
        });
    }

    /// [`Self::request`] for a method that comes as data, as in an action of a page.
    pub(crate) fn request_by_name(
        &self,
        method: &str,
        params: Value,
        done: impl FnOnce(Result<Value, RpcError>) + 'static,
    ) {
        // The command is a setting, so it is read here: the proxy, which may run on another
        // machine, has no settings.
        let command = self.common.config.get_untracked().bridge.bridge_command();
        let Some(command) = command else {
            return done(Err(RpcError::new(
                RpcError::CONNECTION_CLOSED,
                "the bridge is not set up, see bridge.command in the settings",
            )));
        };
        let id = self.last_id.get() + 1;
        self.last_id.set(id);
        let request = Request {
            id,
            method: method.to_string(),
            params,
        };
        self.waiting.borrow_mut().insert(id, Box::new(done));
        self.common.proxy.bridge_request(command, request);
    }

    /// Asks the bridge what it is, which starts it when it does not run.
    pub(crate) fn introduce(
        &self,
        done: impl FnOnce(Result<Initialized, RpcError>) + 'static,
    ) {
        // The proxy knows the folder it has open and introduces Aigent itself.
        let hello = Initialize {
            protocol_version: PROTOCOL_VERSION,
            client: Program {
                name: "Aigent".to_string(),
                version: VERSION.to_string(),
            },
            workspace: self
                .common
                .workspace
                .path
                .clone()
                .unwrap_or_else(|| PathBuf::from("/")),
        };
        let services = self.services;
        self.request(&hello, move |info| {
            if let Ok(info) = &info {
                services.set(Some(info.services.clone()));
            }
            done(info)
        });
    }

    /// Takes what came from the bridge, as the proxy tells it. What is no answer to a request
    /// is returned, for the features it is about.
    pub(crate) fn handle_event(&self, event: Event) -> Option<Event> {
        match &event {
            Event::Exited { .. } => self.runs.set(false),
            // It may be why it could not be started.
            Event::Response { result: Err(_), .. } => {}
            _ => self.runs.set(true),
        }
        match event {
            Event::Response { id, result } => {
                // Taken out first: `done` may send another request.
                let done = self.waiting.borrow_mut().remove(&id);
                match done {
                    Some(done) => done(result),
                    None => tracing::warn!("bridge: nobody asked {id}"),
                }
                None
            }
            // The pages are of the whole window tab, no panel of its own takes them.
            Event::Notification(notification) => match *notification {
                Notification::DocsChanged(changed) => {
                    let handler = self.on_docs_changed.borrow().clone();
                    if let Some(handler) = handler {
                        handler(changed);
                    }
                    None
                }
                other => Some(Event::Notification(Box::new(other))),
            },
            Event::Exited { message } => {
                self.services.set(None);
                self.ended.update(|ended| *ended += 1);
                self.common.show_error(TITLE, message.clone());
                Some(Event::Exited { message })
            }
            event => Some(event),
        }
    }
}

impl ThreadBackend for BridgeData {
    fn is_set_up(&self) -> bool {
        BridgeData::is_set_up(self)
    }

    fn request(&self, method: &'static str, params: Value, done: Answered) {
        self.request_by_name(method, params, done);
    }

    fn answer(&self, id: u64, answer: Value) {
        self.common.proxy.bridge_answer(id, answer);
    }
}
