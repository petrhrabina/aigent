//! The Agent panel of a window tab: the chat with the coding agent of the workspace.
//!
//! The model and the views are the crate `agent_ui`'s. Here they are joined to the app: the
//! model's requests go to the bridge, or to an agent that speaks the Agent Client Protocol,
//! whose processes are the proxy's, and the proxy's notifications feed the model; the message is written in one of the app's editors, whose
//! keys take the app's way through [`KeyPressFocus`].

use std::{cell::Cell, ops::Range, path::PathBuf, rc::Rc};

use agent_ui::{
    AcpBackend, AgentBackend, AgentEvent, AgentPanelData, AgentPanelOptions,
    AgentRequest, ThreadBackend, Threads,
};
use app_types::{
    session::{AgentThreadsChange, LastThread},
    workspace::project_folder,
};
use bridge::Event;
use command::{CommandExecuted, CommandKind, LapceCommand};
use common::CommonData;
use db::{LapceDb, stored};
use editor::{EditorData, editors::Editors};
use floem::{
    reactive::{Scope, SignalGet, SignalUpdate, SignalWith},
    ui_events::keyboard::Modifiers,
    views::editor::core::cursor::CursorAffinity,
};
use floem_rope::Rope;
use keypress::{KeyPressFocus, condition::Condition};
use language::{
    command::{EditCommand, MoveCommand},
    editor::EditType,
    mode::Mode,
    selection::Selection,
};

use crate::{
    agent_store::{Store, list_files},
    bridge::BridgeData,
};

/// The Agent panel's state: the conversation and the editor the message is written in.
#[derive(Clone, Debug)]
pub struct AgentData {
    /// The threads and the one that is shown.
    pub panel: AgentPanelData,
    /// The editor of the message.
    pub editor: EditorData,
    /// The editor of another title of a thread.
    pub(crate) title_editor: EditorData,
    /// The agent, when it is one that speaks the Agent Client Protocol.
    acp: Option<AcpBackend>,
    bridge: BridgeData,
    /// The folder of the project.
    pub(crate) folder: PathBuf,
    /// What the parts of the window tab share.
    pub common: Rc<CommonData>,
}

impl AgentData {
    /// The Agent panel of a window tab. No agent is started: [`AgentData::focused`] does that.
    pub(crate) fn new(
        cx: Scope,
        editors: Editors,
        common: Rc<CommonData>,
        bridge: &BridgeData,
        threads: Threads,
    ) -> Self {
        let editor = editors.make_local(cx, common.clone());
        let title_editor = editors.make_local(cx, common.clone());
        let proxy = common.proxy.clone();
        let config = common.config;
        // The command is a setting, so it is read here and goes with the start: the proxy,
        // which may run on another machine, has no settings.
        let agent: Rc<dyn AgentBackend> = Rc::new(move |request: AgentRequest| {
            let request = match request {
                AgentRequest::Start(start) => {
                    let command = config.get_untracked().agent.agent_command();
                    AgentRequest::Start(start.with_command(command))
                }
                other => other,
            };
            proxy.agent_request(request);
        });
        // A thread belongs to the project whose path it has, letter by letter, so it is written
        // one way: without a slash at the end.
        let folder = common
            .workspace
            .path
            .clone()
            .or_else(std::env::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"));
        let folder = project_folder(&folder);
        let uses_bridge = {
            let config = config.get_untracked();
            let is_set_up = config.bridge.bridge_command().is_some();
            config.agent.uses_bridge(is_set_up)
        };
        let acp = (!uses_bridge).then(|| AcpBackend::new(agent, folder.clone()));
        let backend: Rc<dyn ThreadBackend> = match &acp {
            Some(acp) => Rc::new(acp.clone()),
            None => Rc::new(bridge.clone()),
        };
        let options = AgentPanelOptions {
            threads: Some(threads),
            store: Some(Rc::new(Store::new(common.workspace.clone()))),
            ..AgentPanelOptions::new(&folder)
        };
        let panel = AgentPanelData::new(cx, backend, options);
        // The sessions of an ACP agent end with it.
        if uses_bridge {
            keep_between_sessions(cx, &panel, folder.clone());
        }
        panel.set_files(list_files(&common));
        Self {
            panel,
            folder,
            editor,
            title_editor,
            acp,
            bridge: bridge.clone(),
            common,
        }
    }

    /// Whether the threads are the bridge's, which knows those of every project. An agent that
    /// speaks the Agent Client Protocol knows only its own.
    pub(crate) fn uses_bridge(&self) -> bool {
        self.acp.is_none()
    }

    /// Whether the bridge runs, see [`BridgeData::runs`].
    pub(crate) fn bridge_runs(&self) -> bool {
        self.bridge.runs()
    }

    /// The editor the keys go to: of the message, or of a title while one is written. Tracked.
    pub(crate) fn key_editor(&self) -> &EditorData {
        if self.panel.renaming.with(Option::is_some) {
            &self.title_editor
        } else {
            &self.editor
        }
    }

    /// Applies what an agent that speaks the Agent Client Protocol did, as the proxy tells it.
    pub(crate) fn acp_event(&self, event: AgentEvent) {
        if let Some(acp) = &self.acp {
            acp.handle_event(event, &self.panel);
        }
    }

    /// Applies what the bridge told or asked, as the proxy tells it.
    pub(crate) fn bridge_event(&self, event: Event) {
        if self.acp.is_none() {
            self.panel.handle_event(event);
        }
    }

    /// Starts a new conversation with an empty transcript.
    pub(crate) fn new_thread(&self) {
        self.panel.new_thread();
    }

    /// Asks the agent to stop the turn that runs.
    pub(crate) fn stop_turn(&self) {
        self.panel.cancel();
    }
}

/// Shows the thread of the project at `folder` that was shown last, and stores which one is shown
/// from now on.
fn keep_between_sessions(cx: Scope, panel: &AgentPanelData, folder: PathBuf) {
    let db = LapceDb::global();
    let threads = stored("the state of the agent's threads", db.get_agent_threads())
        .unwrap_or_default();
    if let Some(last) = threads.last.get(&folder) {
        panel.restore(last.id.clone().into(), last.title.clone());
    }

    let last = panel.last;
    let is_first = Cell::new(true);
    cx.create_effect(move |_| {
        let thread = last.get().map(|(id, title)| LastThread {
            id: id.to_string(),
            title,
        });
        // The first is the one that is stored.
        if !is_first.replace(false) {
            let cwd = folder.clone();
            db.save_agent_threads(AgentThreadsChange::Last { cwd, thread });
        }
    });
}

/// The text as written so far. Tracked.
pub(crate) fn text_of(editor: &EditorData) -> String {
    let doc = editor.doc_signal().get();
    doc.buffer.with(|buffer| buffer.to_string())
}

/// Replaces a part of the text and puts the caret behind it.
pub(crate) fn replace_text(editor: &EditorData, range: Range<usize>, text: &str) {
    let end = range.start + text.len();
    let selection =
        Selection::region(range.start, range.end, CursorAffinity::Backward);
    editor
        .doc()
        .do_raw_edit(&[(selection, text)], EditType::Other);
    editor.cursor().update(|cursor| {
        cursor.set_insert(Selection::caret(end, cursor.affinity()))
    });
}

/// Replaces the text and puts the caret at its end.
pub(crate) fn set_text(editor: &EditorData, text: &str) {
    editor.doc().reload(Rope::from(text), true);
    editor.cursor().update(|cursor| {
        cursor.set_insert(Selection::caret(text.len(), cursor.affinity()))
    });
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
            CommandKind::Edit(EditCommand::InsertTab) if self.panel.on_tab() => {
                CommandExecuted::Yes
            }
            // Else it goes to the next control, as in a form: a message has no use for a tab.
            CommandKind::Edit(EditCommand::InsertTab | EditCommand::OutdentLine) => {
                CommandExecuted::No
            }
            CommandKind::Edit(EditCommand::ClipboardPaste)
                if self.panel.renaming.with_untracked(Option::is_none)
                    && self.paste_image() =>
            {
                CommandExecuted::Yes
            }
            // The choices that are shown take the arrows.
            CommandKind::Move(MoveCommand::Up) if self.panel.on_move(false) => {
                CommandExecuted::Yes
            }
            CommandKind::Move(MoveCommand::Down) if self.panel.on_move(true) => {
                CommandExecuted::Yes
            }
            CommandKind::Edit(_)
            | CommandKind::Move(_)
            | CommandKind::MultiSelection(_) => {
                self.key_editor().run_command(command, count, mods)
            }
            _ => CommandExecuted::No,
        }
    }

    fn receive_char(&self, c: &str) {
        let is_renaming = self.panel.renaming.with_untracked(Option::is_some);
        if is_renaming || !self.panel.on_text(c) {
            self.key_editor().receive_char(c);
        }
    }

    fn ime_preedit(&self, text: &str, cursor: Option<(usize, usize)>) {
        self.key_editor().ime_preedit(text, cursor);
    }

    fn ime_commit(&self, text: &str) {
        self.key_editor().editor.clear_preedit();
        self.receive_char(text);
    }
}
