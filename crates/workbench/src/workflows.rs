//! The Workflows panel of a window tab: `workflow_ui`'s panel joined to the bridge and to the
//! pages of the project.

use std::rc::Rc;

use bridge::{Event, Notification};
use common::CommonData;
use editor::editors::Editors;
use floem::reactive::{Scope, SignalWith};
use serde_json::Value;
use workflow_ui::{Answer, Host, Introduced, Workflows, WorkflowsPanel};

use crate::bridge::BridgeData;

struct WindowTabHost {
    common: Rc<CommonData>,
    bridge: BridgeData,
}

impl Host for WindowTabHost {
    fn is_set_up(&self) -> bool {
        self.common
            .config
            .with(|config| config.bridge.bridge_command().is_some())
    }

    fn introduce(&self, done: Introduced) {
        self.bridge
            .introduce(move |info| done(info.map(|info| info.services)));
    }

    fn request(&self, method: &'static str, params: Value, done: Answer) {
        self.bridge.request_by_name(method, params, done);
    }

    fn open_page(&self, route: &str) -> Result<(), String> {
        open_page(route)
    }
}

/// Opens the page with `route` in the centre.
fn open_page(route: &str) -> Result<(), String> {
    Err(format!(
        "{route} cannot be opened: Aigent has no view of pages yet."
    ))
}

pub(crate) fn workflows_of_window_tab(
    cx: Scope,
    bridge: BridgeData,
    editors: Editors,
    common: Rc<CommonData>,
) -> WorkflowsPanel {
    let host = WindowTabHost {
        common: common.clone(),
        bridge,
    };
    WorkflowsPanel::new(cx, Workflows::new(cx, Rc::new(host)), editors, common)
}

/// Takes what the bridge told about workflows.
pub(crate) fn handle_event(workflows: &Workflows, event: &Event) {
    match event {
        Event::Notification(notification) => match notification.as_ref() {
            Notification::WorkflowChanged(changed) => {
                workflows.run_changed(changed.clone())
            }
            Notification::WorkflowTaskChanged(changed) => {
                workflows.task_changed(changed.clone())
            }
            Notification::WorkflowConnection(connection) => {
                workflows.connection_changed(connection)
            }
            Notification::AgentUpdate(_)
            | Notification::AgentStatus(_)
            | Notification::AgentOptions(_)
            | Notification::DocsChanged(_) => {}
        },
        Event::Exited { message } => workflows.bridge_ended(message),
        Event::Response { .. } | Event::Asked { .. } | Event::Withdrawn { .. } => {}
    }
}
