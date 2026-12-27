use std::{
    collections::BTreeMap,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, mpsc::Sender},
};

use ::completion::{CompletionData, inline_completion::InlineCompletionData};
use app_types::{
    debug::LapceBreakpoint,
    focus::{DragContent, Focus},
    hover::{HoverData, MarkdownContent},
    listener::Listener,
    update::ReleaseInfo,
    workspace::LapceWorkspace,
};
use command::{InternalCommand, LapceCommand, LapceWorkbenchCommand, WindowCommand};
use find::Find;
use floem::{
    Timer, ViewId,
    kurbo::Size,
    peniko::kurbo::Point,
    reactive::{Memo, ReadSignal, RwSignal, Scope},
};
use keypress::KeyPressData;
use language::register::Register;
use rpc::{
    RpcError,
    proxy::{ProxyRpcHandler, ProxyStatus},
    terminal::TermId,
};
use settings::LapceConfig;
use terminal::event::{TermEvent, TermNotification};
use ui::focus_target::FocusTargets;

#[derive(Clone)]
pub struct CommonData {
    pub workspace: Arc<LapceWorkspace>,
    pub scope: Scope,
    pub focus: RwSignal<Focus>,
    pub keypress: RwSignal<KeyPressData>,
    pub completion: RwSignal<CompletionData>,
    pub inline_completion: RwSignal<InlineCompletionData>,
    pub hover: HoverData,
    /// What a language server's answer to a hover request shows: the markdown code is above the
    /// editor, which asks.
    pub parse_hover: fn(lsp_types::Hover, &LapceConfig) -> Vec<MarkdownContent>,
    /// What a markdown text shows, with lines of the given height: the markdown code is above
    /// the crates that ask.
    pub parse_markdown: fn(&str, f64, &LapceConfig) -> Vec<MarkdownContent>,
    pub register: RwSignal<Register>,
    pub find: Find,
    pub workbench_size: RwSignal<Size>,
    pub window_origin: RwSignal<Point>,
    pub internal_command: Listener<InternalCommand>,
    pub lapce_command: Listener<LapceCommand>,
    pub workbench_command: Listener<LapceWorkbenchCommand>,
    pub term_tx: Sender<(TermId, TermEvent)>,
    pub term_notification_tx: Sender<TermNotification>,
    pub proxy: ProxyRpcHandler,
    pub view_id: RwSignal<ViewId>,
    pub ui_line_height: Memo<f64>,
    pub dragging: RwSignal<Option<DragContent>>,
    pub config: ReadSignal<Arc<LapceConfig>>,
    pub proxy_status: RwSignal<Option<ProxyStatus>>,
    pub mouse_hover_timer: RwSignal<Option<Timer>>,
    pub breakpoints: RwSignal<BTreeMap<PathBuf, BTreeMap<usize, LapceBreakpoint>>>,
    // the current focused view which will receive keyboard events
    pub keyboard_focus: RwSignal<Option<ViewId>>,
    pub focus_targets: FocusTargets,
    pub window_common: Rc<WindowCommonData>,
}

impl CommonData {
    pub fn show_error(&self, title: &str, message: String) {
        self.internal_command.send(InternalCommand::ShowError {
            title: title.to_string(),
            message,
        });
    }

    /// Moves a file or a folder to the trash, and closes the tabs that have no unsaved text of it.
    pub fn trash(&self, path: PathBuf) {
        self.trash_then(path, || {});
    }

    /// [`trash`](Self::trash), and then runs `then` if the file or folder went there.
    pub fn trash_then(&self, path: PathBuf, then: impl FnOnce() + 'static) {
        let internal_command = self.internal_command;
        let trashed = path.clone();
        let send = self.scope.create_sender(move |result| match result {
            Ok(_) => {
                internal_command
                    .send(InternalCommand::PathDeleted { path: trashed });
                then();
            }
            Err(RpcError { message, .. }) => {
                internal_command.send(InternalCommand::ShowError {
                    title: "Move to Trash".to_string(),
                    message: format!(
                        "Can't move {} to the trash: {}",
                        trashed.display(),
                        message
                    ),
                })
            }
        });
        self.proxy.trash_path(path, send);
    }
}

impl std::fmt::Debug for CommonData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommonData")
            .field("workspace", &self.workspace)
            .finish()
    }
}

#[derive(Clone)]
pub struct WindowCommonData {
    pub window_command: Listener<WindowCommand>,
    pub window_scale: RwSignal<f64>,
    /// The window's size, in the window's own units, before the UI scale applies.
    pub size: RwSignal<Size>,
    /// The window's size in layout units: `size` divided by the UI scale.
    pub layout_size: Memo<Size>,
    pub num_window_tabs: Memo<usize>,
    pub window_maximized: RwSignal<bool>,
    pub window_tab_header_height: RwSignal<f64>,
    pub latest_release: ReadSignal<Arc<Option<ReleaseInfo>>>,
    pub ime_allowed: RwSignal<bool>,
    pub cursor_blink_timer: RwSignal<Option<Timer>>,
    // the value to be update by cursor blinking
    pub hide_cursor: RwSignal<bool>,
    pub app_view_id: RwSignal<ViewId>,
    pub extra_plugin_paths: Arc<Vec<PathBuf>>,
}
