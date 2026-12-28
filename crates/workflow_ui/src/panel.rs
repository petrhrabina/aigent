//! The panel in the window tab: the model with the two editors the user writes in.

use std::rc::Rc;

use app_types::{focus::Focus, panel::kind::PanelKind};
use bridge::workflow::Draft;
use command::{CommandExecuted, CommandKind, LapceCommand};
use common::CommonData;
use editor::{EditorData, editors::Editors};
use floem::{
    reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    ui_events::keyboard::Modifiers,
    views::editor::id::EditorId,
};
use floem_rope::Rope;
use keypress::{KeyPressFocus, condition::Condition};
use language::{command::EditCommand, mode::Mode};

use crate::model::Workflows;

/// The Workflows panel of a window tab.
#[derive(Clone, Debug)]
pub struct WorkflowsPanel {
    pub workflows: Workflows,
    /// The editor of the filter.
    pub filter: EditorData,
    /// The editor of the text of a draft.
    pub draft: EditorData,
    /// Whether the keys go to the draft and not to the filter.
    is_in_draft: RwSignal<bool>,
    pub(crate) common: Rc<CommonData>,
}

impl WorkflowsPanel {
    pub fn new(
        cx: Scope,
        workflows: Workflows,
        editors: Editors,
        common: Rc<CommonData>,
    ) -> Self {
        let filter = editors.make_local(cx, common.clone());
        {
            let doc = filter.doc_signal();
            let text = workflows.filter;
            cx.create_effect(move |_| {
                text.set(doc.get().buffer.with(|buffer| buffer.to_string()));
            });
        }
        let is_in_draft = cx.create_rw_signal(false);
        {
            // The editor of the draft is gone when nothing is edited.
            let editing = workflows.editing;
            cx.create_effect(move |_| {
                if editing.with(Option::is_none) && is_in_draft.get_untracked() {
                    is_in_draft.set(false);
                }
            });
        }
        Self {
            filter,
            draft: editors.make_local(cx, common.clone()),
            is_in_draft,
            workflows,
            common,
        }
    }

    /// The editor the keys go to while the panel has the focus. Tracked.
    pub fn active_editor(&self) -> EditorId {
        if self.is_in_draft.get() {
            self.draft.id()
        } else {
            self.filter.id()
        }
    }

    /// The focus has moved into the editor with `id`; whether it is one of the panel's.
    pub fn follow_focus(&self, id: EditorId) -> bool {
        let is_draft = id == self.draft.id();
        if !is_draft && id != self.filter.id() {
            return false;
        }
        self.is_in_draft.set(is_draft);
        true
    }

    /// Gives the keys to the filter, or to the draft.
    pub(crate) fn focus(&self, is_draft: bool) {
        self.is_in_draft.set(is_draft);
        self.common.focus.set(Focus::Panel(PanelKind::Workflows));
    }

    /// Whether the keys go to the draft, or to the filter. The function takes whether that is
    /// tracked.
    pub(crate) fn has_focus(
        &self,
        is_draft: bool,
    ) -> impl Fn(bool) -> bool + Copy + use<> {
        let (focus, is_in_draft) = (self.common.focus, self.is_in_draft);
        move |is_tracked| {
            let panel = Focus::Panel(PanelKind::Workflows);
            if is_tracked {
                focus.get() == panel && is_in_draft.get() == is_draft
            } else {
                focus.get_untracked() == panel
                    && is_in_draft.get_untracked() == is_draft
            }
        }
    }

    /// Opens the editor on the text of a draft.
    pub(crate) fn edit(&self, run: &str, draft: &Draft) {
        self.draft
            .doc()
            .reload(Rope::from(draft.message.as_str()), true);
        let edited = (run.to_string(), draft.id.clone());
        self.workflows.editing.set(Some(edited));
        self.focus(true);
    }

    /// The text of the draft as it is written, untracked.
    pub(crate) fn draft_text(&self) -> String {
        let doc = self.draft.doc();
        doc.buffer.with_untracked(|buffer| buffer.to_string())
    }

    fn editor(&self) -> &EditorData {
        if self.is_in_draft.get_untracked() {
            &self.draft
        } else {
            &self.filter
        }
    }
}

impl KeyPressFocus for WorkflowsPanel {
    fn get_mode(&self) -> Mode {
        Mode::Insert
    }

    fn check_condition(&self, condition: Condition) -> bool {
        matches!(condition, Condition::PanelFocus)
    }

    fn run_command(
        &self,
        command: &LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted {
        match &command.kind {
            // The filter has one line.
            CommandKind::Edit(EditCommand::InsertNewLine)
                if !self.is_in_draft.get_untracked() =>
            {
                CommandExecuted::Yes
            }
            CommandKind::Edit(_)
            | CommandKind::Move(_)
            | CommandKind::MultiSelection(_) => {
                self.editor().run_command(command, count, mods)
            }
            _ => CommandExecuted::No,
        }
    }

    fn receive_char(&self, c: &str) {
        self.editor().receive_char(c);
    }

    fn ime_preedit(&self, text: &str, cursor: Option<(usize, usize)>) {
        self.editor().ime_preedit(text, cursor);
    }

    fn ime_commit(&self, text: &str) {
        self.editor().ime_commit(text);
    }
}
