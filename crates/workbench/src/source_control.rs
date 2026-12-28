use std::{path::PathBuf, rc::Rc};

use floem::{
    reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    ui_events::keyboard::Modifiers,
};
use indexmap::IndexMap;
use language::{
    cursor::CursorAffinity, editor::EditType, mode::Mode, selection::Selection,
};
use rpc::{
    RpcError,
    proxy::ProxyResponse,
    source_control::{FileDiff, LineCounts},
};

use command::{CommandExecuted, CommandKind};
use common::CommonData;
use editor::{EditorData, editors::Editors};
use keypress::{KeyPressFocus, condition::Condition};

#[derive(Clone, Debug)]
pub struct SourceControlData {
    // VCS modified files & whether they should be included in the next commit
    pub file_diffs: RwSignal<IndexMap<PathBuf, (FileDiff, bool)>>,
    /// How many lines the changes add and remove.
    pub(crate) lines: RwSignal<LineCounts>,
    pub branch: RwSignal<String>,
    pub branches: RwSignal<im::Vector<String>>,
    pub tags: RwSignal<im::Vector<String>>,
    pub editor: EditorData,
    /// Whether a commit is on its way that git has not answered.
    committing: RwSignal<bool>,
    pub common: Rc<CommonData>,
}

impl KeyPressFocus for SourceControlData {
    fn get_mode(&self) -> Mode {
        Mode::Insert
    }

    fn check_condition(&self, condition: Condition) -> bool {
        matches!(
            condition,
            Condition::PanelFocus | Condition::SourceControlFocus
        )
    }

    fn run_command(
        &self,
        command: &command::LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted {
        match &command.kind {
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

impl SourceControlData {
    pub fn new(cx: Scope, editors: Editors, common: Rc<CommonData>) -> Self {
        Self {
            file_diffs: cx.create_rw_signal(IndexMap::new()),
            lines: cx.create_rw_signal(LineCounts::default()),
            branch: cx.create_rw_signal("".to_string()),
            branches: cx.create_rw_signal(im::Vector::new()),
            tags: cx.create_rw_signal(im::Vector::new()),
            editor: editors.make_local(cx, common.clone()),
            committing: cx.create_rw_signal(false),
            common,
        }
    }

    /// Commits the ticked files. The message stays in its field until git has made the commit.
    pub fn commit(&self) {
        if self.committing.get_untracked() {
            return;
        }
        let diffs: Vec<FileDiff> = self.file_diffs.with_untracked(|file_diffs| {
            file_diffs
                .iter()
                .filter_map(
                    |(_, (diff, checked))| {
                        if *checked { Some(diff) } else { None }
                    },
                )
                .cloned()
                .collect()
        });
        if diffs.is_empty() {
            return;
        }

        let doc = self.editor.doc();
        let text = doc.buffer.with_untracked(|buffer| buffer.to_string());
        let message = text.trim().to_string();
        if message.is_empty() {
            return;
        }

        let committing = self.committing;
        committing.set(true);
        let send = self.common.scope.create_sender(
            move |result: Result<ProxyResponse, RpcError>| {
                committing.set(false);
                // The proxy shows the person why.
                if result.is_err() {
                    return;
                }
                // What was typed since stays, and where the text itself was changed, all of it.
                let now = doc.buffer.with_untracked(|buffer| buffer.to_string());
                if let Some(start) = now.find(&text) {
                    let sent = Selection::region(
                        start,
                        start + text.len(),
                        CursorAffinity::Backward,
                    );
                    doc.do_raw_edit(&[(sent, "")], EditType::Delete);
                }
            },
        );
        self.common.proxy.git_commit(message, diffs, send);
    }
}
