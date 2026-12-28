//! A bridge that runs as a process behind the panel, as in Aigent but without the proxy.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use agent_ui::{AgentPanelData, Answered, ThreadBackend};
use bridge::{Client, Command, Event, Launch, Program, Request};
use floem::reactive::{ExtSendTrigger, register_ext_trigger};
use serde_json::Value;

/// Sends the requests of a panel to a bridge.
pub struct LiveBridge {
    client: Client,
    launch: Launch,
    last_id: Cell<u64>,
    waiting: RefCell<HashMap<u64, Answered>>,
}

impl LiveBridge {
    /// The bridge `command` starts. Its events come to `emit`, which hands them to
    /// [`LiveBridge::handle_event`] on the thread of the panel.
    pub fn new(
        command: Command,
        workspace: PathBuf,
        emit: impl Fn(Event) + Send + Sync + 'static,
    ) -> Self {
        let program = Program {
            name: "agent_ui".to_string(),
            version: "0".to_string(),
        };
        Self {
            client: Client::new(program, emit).expect("the thread of the bridge"),
            launch: Launch { command, workspace },
            last_id: Cell::new(0),
            waiting: RefCell::default(),
        }
    }

    pub fn handle_event(&self, event: Event, panel: &AgentPanelData) {
        match event {
            Event::Response { id, result } => {
                let done = self.waiting.borrow_mut().remove(&id);
                done.expect("a request that waits")(result);
            }
            event => panel.handle_event(event),
        }
    }
}

impl ThreadBackend for LiveBridge {
    fn request(&self, method: &'static str, params: Value, done: Answered) {
        let id = self.last_id.get() + 1;
        self.last_id.set(id);
        self.waiting.borrow_mut().insert(id, done);
        let method = method.to_string();
        let request = Request { id, method, params };
        self.client.send(self.launch.clone(), request);
    }

    fn answer(&self, id: u64, answer: Value) {
        self.client.answer(id, Ok(answer));
    }
}

/// Makes a function that hands events from any thread to `handler` on this one, the UI thread,
/// in their order.
pub fn ui_events(
    handler: impl Fn(Event) + 'static,
) -> impl Fn(Event) + Send + Sync + 'static {
    let queue: Arc<Mutex<VecDeque<Event>>> = Arc::default();
    let trigger = ExtSendTrigger::new();
    let pending = queue.clone();
    trigger.on_delivery(move || {
        loop {
            let event = pending.lock().expect("no panic").pop_front();
            match event {
                Some(event) => handler(event),
                None => break,
            }
        }
    });
    move |event| {
        queue.lock().expect("no panic").push_back(event);
        register_ext_trigger(trigger);
    }
}
