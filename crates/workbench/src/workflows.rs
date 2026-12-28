//! The Workflows panel of a window tab: `workflow_ui`'s panel joined to the bridge and to the
//! pages of the project.

use std::rc::Rc;

use bridge::{Event, Notification};
use common::CommonData;
use editor::editors::Editors;
use floem::reactive::{Effect, Scope};
use serde_json::Value;
use workflow_ui::{Answer, Host, Introduced, Workflows, WorkflowsPanel};

use crate::bridge::BridgeData;

struct WindowTabHost {
    bridge: BridgeData,
    /// Shows the page with a route.
    open_page: Box<dyn Fn(&str)>,
}

impl Host for WindowTabHost {
    fn is_set_up(&self) -> bool {
        self.bridge.is_set_up()
    }

    fn introduce(&self, done: Introduced) {
        self.bridge
            .introduce(move |info| done(info.map(|info| info.services)));
    }

    fn request(&self, method: &'static str, params: Value, done: Answer) {
        self.bridge.request_by_name(method, params, done);
    }

    fn open_page(&self, route: &str) -> Result<(), String> {
        if Effect::untrack(|| self.bridge.offers("docs")) == Some(false) {
            return Err("This project has no pages, so there is nothing to open. The page is \
                        in the project Builders."
                .to_string());
        }
        // What is wrong with a page is said in its tab.
        (self.open_page)(route);
        Ok(())
    }
}

/// Whether the project can have workflows, as far as is known. Tracked.
pub(crate) fn may_be_offered(bridge: &BridgeData) -> bool {
    bridge.is_set_up() && bridge.offers("workflow") != Some(false)
}

/// The panel of a window tab. `open_page` shows the page with a route.
pub(crate) fn workflows_of_window_tab(
    cx: Scope,
    bridge: BridgeData,
    editors: Editors,
    common: Rc<CommonData>,
    open_page: impl Fn(&str) + 'static,
) -> WorkflowsPanel {
    let host = WindowTabHost {
        bridge,
        open_page: Box::new(open_page),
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
