//! The Agent panel of a window tab: the chat with the coding agent of the workspace.
//!
//! The model and the views are the crate `agent_ui`'s. Here they are joined to the app: the
//! model's requests go to the proxy, which owns the agent's process, and the proxy's
//! notifications feed the model; the message is written in one of the app's editors, whose
//! keys take the app's way through [`KeyPressFocus`].

use std::{path::PathBuf, rc::Rc};

use agent_ui::{
    AgentBackend, AgentEvent, AgentPanelData, AgentPanelOptions, AgentRequest,
    ConnectionState,
};
use command::{CommandExecuted, CommandKind, LapceCommand};
use common::CommonData;
use editor::{EditorData, editors::Editors};
use floem::{
    reactive::{Scope, SignalGet, SignalWith},
    ui_events::keyboard::Modifiers,
};
use floem_rope::Rope;
use keypress::{KeyPressFocus, condition::Condition};
use language::{command::EditCommand, mode::Mode};

/// The Agent panel's state: the conversation and the editor the message is written in.
#[derive(Clone, Debug)]
pub struct AgentData {
    /// The connection to the agent and the transcript.
    pub panel: AgentPanelData,
    /// The editor of the message.
    pub editor: EditorData,
    /// What the parts of the window tab share.
    pub common: Rc<CommonData>,
}

impl AgentData {
    /// The Agent panel of a window tab. No agent is started: [`AgentData::focused`] does that.
    pub fn new(cx: Scope, editors: Editors, common: Rc<CommonData>) -> Self {
        let editor = editors.make_local(cx, common.clone());
        let proxy = common.proxy.clone();
        let config = common.config;
        // The command is a setting, so it is read here and goes with the start: the proxy,
        // which may run on another machine, has no settings.
        let backend: Rc<dyn AgentBackend> = Rc::new(move |request: AgentRequest| {
            let request = match request {
                AgentRequest::Start(start) => {
                    let command = config.get_untracked().agent.agent_command();
                    AgentRequest::Start(start.with_command(command))
                }
                other => other,
            };
            proxy.agent_request(request);
        });
        // The proxy starts the agent in the folder it has open; this one is for the model.
        let folder = common
            .workspace
            .path
            .clone()
            .or_else(std::env::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"));
        let panel = AgentPanelData::new(cx, backend, AgentPanelOptions::new(folder));
        Self {
            panel,
            editor,
            common,
        }
    }

    /// The message has got the focus: starts the agent if it was never started. An agent that
    /// was stopped, has failed or has exited is started again only by the panel's buttons.
    pub(crate) fn focused(&self) {
        if self.panel.connection.get_untracked() == ConnectionState::Idle {
            self.panel.start();
        }
    }

    /// Applies what the agent did, as the proxy tells it.
    pub fn handle_event(&self, event: AgentEvent) {
        self.panel.handle_event(event);
    }

    /// Starts a new conversation with an empty transcript.
    pub fn new_thread(&self) {
        self.panel.new_thread();
    }

    /// Asks the agent to stop the turn that runs.
    pub(crate) fn stop_turn(&self) {
        self.panel.cancel();
    }

    /// The message as written so far. Tracked.
    pub fn message(&self) -> String {
        let doc = self.editor.doc_signal().get();
        doc.buffer.with(|buffer| buffer.to_string())
    }

    /// Empties the message.
    pub(crate) fn clear_message(&self) {
        self.editor.doc().reload(Rope::from(""), true);
    }
}

impl KeyPressFocus for AgentData {
    fn get_mode(&self) -> Mode {
        Mode::Insert
    }

    fn check_condition(&self, condition: Condition) -> bool {
        matches!(condition, Condition::PanelFocus | Condition::AgentFocus)
    }

    fn run_command(
        &self,
        command: &LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted {
        match &command.kind {
            // Enter sends the message; with Shift it is the editor's, which breaks the line.
            CommandKind::Edit(EditCommand::InsertNewLine)
                if self.panel.on_enter(mods.contains(Modifiers::SHIFT)) =>
            {
                CommandExecuted::Yes
            }
            // Escape stops the turn that runs; with none it is the editor's, as elsewhere.
            CommandKind::Edit(EditCommand::NormalMode) if self.panel.on_escape() => {
                CommandExecuted::Yes
            }
            CommandKind::Edit(_)
            | CommandKind::Move(_)
            | CommandKind::MultiSelection(_) => {
                self.editor.run_command(command, count, mods)
            }
            _ => CommandExecuted::No,
        }
    }

    fn receive_char(&self, c: &str) {
        self.editor.receive_char(c);
    }

    fn ime_preedit(&self, text: &str, cursor: Option<(usize, usize)>) {
        self.editor.ime_preedit(text, cursor);
    }

    fn ime_commit(&self, text: &str) {
        self.editor.ime_commit(text);
    }
}
