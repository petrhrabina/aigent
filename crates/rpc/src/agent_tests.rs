//! The messages of the Agent panel as a remote proxy gets and sends them: JSON, one a line.

use acp::{AgentCommand, ContentBlock, Event, ExitStatus, SessionId};
use agent::{AgentEvent, AgentRequest, AgentStart};

use crate::{core::CoreNotification, proxy::ProxyNotification};

fn request_over_the_wire(request: AgentRequest) -> AgentRequest {
    let sent = ProxyNotification::AgentRequest { request };
    let json = serde_json::to_string(&sent).unwrap();
    assert!(
        json.starts_with(r#"{"method":"agent_request","params":"#),
        "{json}"
    );
    match serde_json::from_str(&json).unwrap() {
        ProxyNotification::AgentRequest { request } => request,
        other => panic!("{other:?}"),
    }
}

fn event_over_the_wire(event: AgentEvent) -> AgentEvent {
    let sent = CoreNotification::AgentEvent { event };
    let json = serde_json::to_string(&sent).unwrap();
    assert!(
        json.starts_with(r#"{"method":"agent_event","params":"#),
        "{json}"
    );
    match serde_json::from_str(&json).unwrap() {
        CoreNotification::AgentEvent { event } => event,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_request_of_the_panel_reaches_the_proxy_as_sent() {
    let command = AgentCommand::new("claude-agent-acp")
        .args(["--one", "two"])
        .env("KEY", "value");
    for request in [
        AgentRequest::Start(AgentStart::new("/work").with_command(command)),
        AgentRequest::Start(AgentStart::new("/work")),
        AgentRequest::NewSession,
        AgentRequest::Prompt {
            session: SessionId::new("s1"),
            content: vec![ContentBlock::text("two\nlines")],
        },
        AgentRequest::Cancel {
            session: SessionId::new("s1"),
        },
        AgentRequest::Stop,
    ] {
        assert_eq!(request_over_the_wire(request.clone()), request);
    }
}

#[test]
fn an_event_of_the_agent_reaches_the_panel_as_sent() {
    for event in [
        AgentEvent::Started {
            agent_name: "Fake ACP Agent".to_string(),
            protocol: 1,
        },
        AgentEvent::SessionCreated {
            session: SessionId::new("s1"),
            modes: None,
            config_options: vec![serde_json::json!({"id": "model"})],
        },
        AgentEvent::StartFailed {
            message: "could not start `nothing`".to_string(),
        },
        AgentEvent::Acp(Event::Exited {
            status: Some(ExitStatus {
                code: Some(3),
                signal: None,
            }),
            expected: false,
        }),
    ] {
        assert_eq!(event_over_the_wire(event.clone()), event);
    }
}
