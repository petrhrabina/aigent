use std::{any::Any, path::PathBuf, rc::Rc};

pub use floem::views::editor::command::CommandExecuted;
use floem::{
    ViewId, peniko::kurbo::Vec2, ui_events::keyboard::Modifiers,
    views::editor::command::Command,
};
use indexmap::IndexMap;
use language::command::{
    EditCommand, FocusCommand, MoveCommand, MultiSelectionCommand, ScrollCommand,
};
use lsp_types::{CodeActionOrCommand, Position, WorkspaceEdit};
use rpc::{
    dap_types::{DapId, RunDebugConfig},
    plugin::{PluginId, VoltID},
    terminal::{TermId, TerminalProfile},
};
use serde_json::Value;
use strum::{EnumMessage, IntoEnumIterator};
use strum_macros::{Display, EnumIter, EnumString, IntoStaticStr};

use app_types::{
    alert::AlertButton,
    debug::RunDebugMode,
    editor_location::EditorLocation,
    editor_tab::EditorTabChild,
    id::{EditorTabId, WindowTabId},
    split::{SplitDirection, SplitMoveDirection, TabCloseKind},
    workspace::{LapceWorkspace, ShowThread},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LapceCommand {
    pub kind: CommandKind,
    pub data: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandKind {
    Workbench(LapceWorkbenchCommand),
    Edit(EditCommand),
    Move(MoveCommand),
    Scroll(ScrollCommand),
    Focus(FocusCommand),
    MultiSelection(MultiSelectionCommand),
}

impl CommandKind {
    pub fn desc(&self) -> Option<&'static str> {
        match &self {
            CommandKind::Workbench(cmd) => cmd.get_message(),
            // What Escape does. Its name in the library is from Vim.
            CommandKind::Edit(EditCommand::NormalMode) => {
                Some("Cancel Selections and Search")
            }
            CommandKind::Edit(cmd) => cmd.get_message(),
            CommandKind::Move(cmd) => cmd.get_message(),
            CommandKind::Scroll(cmd) => cmd.get_message(),
            CommandKind::Focus(cmd) => cmd.get_message(),
            CommandKind::MultiSelection(cmd) => cmd.get_message(),
        }
    }

    pub fn str(&self) -> &'static str {
        match &self {
            CommandKind::Workbench(cmd) => cmd.into(),
            CommandKind::Edit(cmd) => cmd.into(),
            CommandKind::Move(cmd) => cmd.into(),
            CommandKind::Scroll(cmd) => cmd.into(),
            CommandKind::Focus(cmd) => cmd.into(),
            CommandKind::MultiSelection(cmd) => cmd.into(),
        }
    }

    /// The command of the library, or `None` for one of its Vim modes.
    pub fn from_library(cmd: Command) -> Option<Self> {
        Some(match cmd {
            Command::Edit(cmd) => CommandKind::Edit(cmd),
            Command::Move(cmd) => CommandKind::Move(cmd),
            Command::Scroll(cmd) => CommandKind::Scroll(cmd),
            Command::MultiSelection(cmd) => CommandKind::MultiSelection(cmd),
            Command::MotionMode(_) => return None,
        })
    }
}

/// The commands of the library that do something only in its Vim modes.
fn is_for_vim(command: &EditCommand) -> bool {
    use EditCommand::*;
    matches!(
        command,
        Yank | Paste
            | PasteBefore
            | InsertMode
            | InsertFirstNonBlank
            | Append
            | AppendEndOfLine
            | ToggleVisualMode
            | ToggleLinewiseVisualMode
            | ToggleBlockwiseVisualMode
            | DeleteForwardAndInsert
            | DeleteWordAndInsert
            | DeleteLineAndInsert
            | DeleteToEndOfLineAndInsert
    )
}

/// The commands of the library that take the next character, which only its Vim modes give them.
fn waits_for_a_character(command: &FocusCommand) -> bool {
    use FocusCommand::*;
    matches!(
        command,
        InlineFindLeft
            | InlineFindRight
            | RepeatLastInlineFind
            | OnScreenFind
            | CreateMark
            | GoToMark
    )
}

pub fn lapce_internal_commands() -> IndexMap<String, LapceCommand> {
    let mut commands = IndexMap::new();

    for c in LapceWorkbenchCommand::iter() {
        let command = LapceCommand {
            kind: CommandKind::Workbench(c.clone()),
            data: None,
        };
        commands.insert(c.to_string(), command);
    }

    for c in EditCommand::iter().filter(|c| !is_for_vim(c)) {
        let command = LapceCommand {
            kind: CommandKind::Edit(c.clone()),
            data: None,
        };
        commands.insert(c.to_string(), command);
    }

    for c in MoveCommand::iter() {
        let command = LapceCommand {
            kind: CommandKind::Move(c.clone()),
            data: None,
        };
        commands.insert(c.to_string(), command);
    }

    for c in ScrollCommand::iter() {
        let command = LapceCommand {
            kind: CommandKind::Scroll(c.clone()),
            data: None,
        };
        commands.insert(c.to_string(), command);
    }

    for c in FocusCommand::iter().filter(|c| !waits_for_a_character(c)) {
        let command = LapceCommand {
            kind: CommandKind::Focus(c.clone()),
            data: None,
        };
        commands.insert(c.to_string(), command);
    }

    for c in MultiSelectionCommand::iter() {
        let command = LapceCommand {
            kind: CommandKind::MultiSelection(c.clone()),
            data: None,
        };
        commands.insert(c.to_string(), command);
    }

    commands
}

#[derive(
    Display,
    EnumString,
    EnumIter,
    Clone,
    PartialEq,
    Eq,
    Debug,
    EnumMessage,
    IntoStaticStr,
)]
pub enum LapceWorkbenchCommand {
    #[strum(serialize = "open_folder")]
    #[strum(message = "Open Folder")]
    OpenFolder,

    #[strum(serialize = "close_folder")]
    #[strum(message = "Close Folder")]
    CloseFolder,

    #[strum(serialize = "open_file")]
    #[strum(message = "Open File")]
    OpenFile,

    #[strum(serialize = "show_call_hierarchy")]
    #[strum(message = "Show Call Hierarchy")]
    ShowCallHierarchy,

    #[strum(serialize = "find_references")]
    #[strum(message = "Find References")]
    FindReferences,

    #[strum(serialize = "go_to_implementation")]
    #[strum(message = "Go to Implementation")]
    GoToImplementation,

    #[strum(serialize = "reveal_in_panel")]
    #[strum(message = "Reveal in Panel")]
    RevealInPanel,

    #[strum(serialize = "source_control_open_active_file_remote_url")]
    #[strum(message = "Source Control: Open Remote File Url")]
    SourceControlOpenActiveFileRemoteUrl,

    #[cfg(not(target_os = "macos"))]
    #[strum(serialize = "reveal_in_file_explorer")]
    #[strum(message = "Reveal in System File Explorer")]
    RevealInFileExplorer,

    #[cfg(target_os = "macos")]
    #[strum(serialize = "reveal_in_file_explorer")]
    #[strum(message = "Reveal in Finder")]
    RevealInFileExplorer,

    #[strum(serialize = "run_in_terminal")]
    #[strum(message = "Run in Terminal")]
    RunInTerminal,

    #[strum(serialize = "reveal_active_file_in_file_explorer")]
    #[strum(message = "Reveal Active File in File Explorer")]
    RevealActiveFileInFileExplorer,

    #[strum(serialize = "file_explorer.rename")]
    #[strum(message = "Rename File")]
    FileExplorerRename,

    #[strum(serialize = "file_explorer.trash")]
    #[strum(message = "Trash File")]
    FileExplorerTrash,

    #[strum(serialize = "open_ui_inspector")]
    #[strum(message = "Open Internal UI Inspector")]
    OpenUIInspector,

    #[strum(serialize = "show_env")]
    #[strum(message = "Show Environment")]
    ShowEnvironment,

    #[strum(serialize = "change_color_theme")]
    #[strum(message = "Change Color Theme")]
    ChangeColorTheme,

    #[strum(serialize = "change_icon_theme")]
    #[strum(message = "Change Icon Theme")]
    ChangeIconTheme,

    #[strum(serialize = "open_settings")]
    #[strum(message = "Open Settings")]
    OpenSettings,

    #[strum(serialize = "open_settings_file")]
    #[strum(message = "Open Settings File")]
    OpenSettingsFile,

    #[strum(serialize = "open_settings_directory")]
    #[strum(message = "Open Settings Directory")]
    OpenSettingsDirectory,

    #[strum(serialize = "open_theme_color_settings")]
    #[strum(message = "Open Theme Color Settings")]
    OpenThemeColorSettings,

    #[strum(serialize = "open_keyboard_shortcuts")]
    #[strum(message = "Open Keyboard Shortcuts")]
    OpenKeyboardShortcuts,

    #[strum(serialize = "open_keyboard_shortcuts_file")]
    #[strum(message = "Open Keyboard Shortcuts File")]
    OpenKeyboardShortcutsFile,

    #[strum(serialize = "open_markdown_preview")]
    #[strum(message = "Open Markdown Preview")]
    OpenMarkdownPreview,

    #[strum(serialize = "open_markdown_preview_to_the_side")]
    #[strum(message = "Open Markdown Preview to the Side")]
    OpenMarkdownPreviewToTheSide,

    #[strum(serialize = "toggle_markdown_preview")]
    #[strum(message = "Toggle Markdown Preview")]
    ToggleMarkdownPreview,

    #[strum(serialize = "open_page")]
    #[strum(message = "Open Page")]
    OpenPage,

    #[strum(serialize = "toggle_pages_focus")]
    #[strum(message = "Toggle Pages Focus")]
    TogglePagesFocus,

    #[strum(serialize = "toggle_pages_visual")]
    #[strum(message = "Toggle Pages Visual")]
    TogglePagesVisual,

    #[strum(serialize = "open_log_file")]
    #[strum(message = "Open Log File")]
    OpenLogFile,

    #[strum(serialize = "open_error_log")]
    #[strum(message = "Open Error Log")]
    OpenErrorLog,

    #[strum(serialize = "open_logs_directory")]
    #[strum(message = "Open Logs Directory")]
    OpenLogsDirectory,

    #[strum(serialize = "open_themes_directory")]
    #[strum(message = "Open Themes Directory")]
    OpenThemesDirectory,

    #[strum(serialize = "open_plugins_directory")]
    #[strum(message = "Open Plugins Directory")]
    OpenPluginsDirectory,

    #[strum(serialize = "open_grammars_directory")]
    #[strum(message = "Open Grammars Directory")]
    OpenGrammarsDirectory,

    #[strum(serialize = "open_queries_directory")]
    #[strum(message = "Open Queries Directory")]
    OpenQueriesDirectory,

    #[strum(serialize = "zoom_in")]
    #[strum(message = "Zoom In")]
    ZoomIn,

    #[strum(serialize = "zoom_out")]
    #[strum(message = "Zoom Out")]
    ZoomOut,

    #[strum(serialize = "zoom_reset")]
    #[strum(message = "Reset Zoom")]
    ZoomReset,

    #[strum(serialize = "close_window_tab")]
    #[strum(message = "Close Current Window Tab")]
    CloseWindowTab,

    #[strum(serialize = "new_window_tab")]
    #[strum(message = "Create New Window Tab")]
    NewWindowTab,

    #[strum(serialize = "new_terminal_tab")]
    #[strum(message = "Create New Terminal Tab")]
    NewTerminalTab,

    #[strum(serialize = "close_terminal_tab")]
    #[strum(message = "Close Terminal Tab")]
    CloseTerminalTab,

    #[strum(serialize = "next_terminal_tab")]
    #[strum(message = "Next Terminal Tab")]
    NextTerminalTab,

    #[strum(serialize = "previous_terminal_tab")]
    #[strum(message = "Previous Terminal Tab")]
    PreviousTerminalTab,

    #[strum(serialize = "next_window_tab")]
    #[strum(message = "Go To Next Window Tab")]
    NextWindowTab,

    #[strum(serialize = "previous_window_tab")]
    #[strum(message = "Go To Previous Window Tab")]
    PreviousWindowTab,

    #[strum(serialize = "reload_window")]
    #[strum(message = "Reload Window")]
    ReloadWindow,

    #[strum(message = "New Window")]
    #[strum(serialize = "new_window")]
    NewWindow,

    #[strum(message = "Close Window")]
    #[strum(serialize = "close_window")]
    CloseWindow,

    #[strum(message = "New File")]
    #[strum(serialize = "new_file")]
    NewFile,

    #[strum(message = "Go To Line")]
    #[strum(serialize = "palette.line")]
    PaletteLine,

    #[strum(serialize = "palette")]
    #[strum(message = "Go to File")]
    Palette,

    #[strum(message = "Go To Symbol In File")]
    #[strum(serialize = "palette.symbol")]
    PaletteSymbol,

    #[strum(message = "Go To Symbol In Workspace")]
    #[strum(serialize = "palette.workspace_symbol")]
    PaletteWorkspaceSymbol,

    #[strum(message = "Command Palette")]
    #[strum(serialize = "palette.command")]
    PaletteCommand,

    #[strum(message = "Open Recent Workspace")]
    #[strum(serialize = "palette.workspace")]
    PaletteWorkspace,

    #[strum(message = "Run Task")]
    #[strum(serialize = "palette.task")]
    PaletteTask,

    #[strum(message = "Source Control: Checkout")]
    #[strum(serialize = "palette.scm_references")]
    PaletteSCMReferences,

    #[strum(message = "List Palette Types")]
    #[strum(serialize = "palette.palette_help")]
    PaletteHelp,

    #[strum(message = "List Palette Types and Files")]
    #[strum(serialize = "palette.palette_help_and_file")]
    PaletteHelpAndFile,

    #[strum(message = "Restart Task")]
    #[strum(serialize = "restart_task")]
    RestartTask,

    #[strum(message = "Stop Task")]
    #[strum(serialize = "stop_task")]
    StopTask,

    #[strum(serialize = "source_control.checkout_reference")]
    CheckoutReference,

    #[strum(serialize = "toggle_maximized_panel")]
    ToggleMaximizedPanel,

    #[strum(serialize = "hide_panel")]
    HidePanel,

    #[strum(serialize = "show_panel")]
    ShowPanel,

    /// Toggles the panel passed in parameter.
    #[strum(serialize = "toggle_panel_focus")]
    TogglePanelFocus,

    /// Toggles the panel passed in parameter.
    #[strum(serialize = "toggle_panel_visual")]
    TogglePanelVisual,

    #[strum(message = "Toggle Left Panel")]
    #[strum(serialize = "toggle_panel_left_visual")]
    TogglePanelLeftVisual,

    #[strum(message = "Toggle Right Panel")]
    #[strum(serialize = "toggle_panel_right_visual")]
    TogglePanelRightVisual,

    #[strum(message = "Toggle Bottom Panel")]
    #[strum(serialize = "toggle_panel_bottom_visual")]
    TogglePanelBottomVisual,

    // Focus toggle commands
    #[strum(message = "Toggle Terminal Focus")]
    #[strum(serialize = "toggle_terminal_focus")]
    ToggleTerminalFocus,

    #[strum(serialize = "toggle_source_control_focus")]
    ToggleSourceControlFocus,

    #[strum(message = "Toggle Plugin Focus")]
    #[strum(serialize = "toggle_plugin_focus")]
    TogglePluginFocus,

    #[strum(message = "Toggle File Explorer Focus")]
    #[strum(serialize = "toggle_file_explorer_focus")]
    ToggleFileExplorerFocus,

    #[strum(message = "Toggle Problem Focus")]
    #[strum(serialize = "toggle_problem_focus")]
    ToggleProblemFocus,

    #[strum(message = "Toggle Search Focus")]
    #[strum(serialize = "toggle_search_focus")]
    ToggleSearchFocus,

    #[strum(message = "Toggle Workflows Focus")]
    #[strum(serialize = "toggle_workflows_focus")]
    ToggleWorkflowsFocus,

    #[strum(message = "Toggle Agent Focus")]
    #[strum(serialize = "toggle_agent_focus")]
    ToggleAgentFocus,

    // Visual toggle commands
    #[strum(serialize = "toggle_terminal_visual")]
    ToggleTerminalVisual,

    #[strum(serialize = "toggle_source_control_visual")]
    ToggleSourceControlVisual,

    #[strum(serialize = "toggle_plugin_visual")]
    TogglePluginVisual,

    #[strum(serialize = "toggle_file_explorer_visual")]
    ToggleFileExplorerVisual,

    #[strum(message = "Toggle Workflows Visual")]
    #[strum(serialize = "toggle_workflows_visual")]
    ToggleWorkflowsVisual,

    #[strum(serialize = "toggle_problem_visual")]
    ToggleProblemVisual,

    #[strum(serialize = "toggle_debug_visual")]
    ToggleDebugVisual,

    #[strum(serialize = "toggle_search_visual")]
    ToggleSearchVisual,

    #[strum(message = "Toggle Agent Visual")]
    #[strum(serialize = "toggle_agent_visual")]
    ToggleAgentVisual,

    /// Gives the agent's column the place of the centre, or takes it back.
    #[strum(message = "Toggle Agent Maximized")]
    #[strum(serialize = "toggle_agent_maximized")]
    ToggleAgentMaximized,

    #[strum(serialize = "focus_editor")]
    FocusEditor,

    #[strum(serialize = "focus_terminal")]
    FocusTerminal,

    #[strum(message = "Source Control: Init")]
    #[strum(serialize = "source_control_init")]
    SourceControlInit,

    #[strum(serialize = "source_control_commit")]
    SourceControlCommit,

    #[strum(message = "Source Control: Copy Remote File Url")]
    #[strum(serialize = "source_control_copy_active_file_remote_url")]
    SourceControlCopyActiveFileRemoteUrl,

    #[strum(message = "Source Control: Discard File Changes")]
    #[strum(serialize = "source_control_discard_active_file_changes")]
    SourceControlDiscardActiveFileChanges,

    #[strum(serialize = "source_control_discard_target_file_changes")]
    SourceControlDiscardTargetFileChanges,

    /// Shows a new conversation with the agent and focuses its message.
    #[strum(message = "Agent: New Thread")]
    #[strum(serialize = "agent_new_thread")]
    AgentNewThread,

    /// Lists the threads of the project in the Agent panel, or closes the list.
    #[strum(message = "Agent: Show Threads")]
    #[strum(serialize = "agent_show_threads")]
    AgentShowThreads,

    /// Lets the user choose the account of a new conversation.
    #[strum(message = "Agent: New Thread With Account")]
    #[strum(serialize = "agent_new_thread_with_account")]
    AgentNewThreadWithAccount,

    /// Shows what the agent may be allowed without asking, to choose from.
    #[strum(message = "Agent: Change Mode")]
    #[strum(serialize = "agent_change_mode")]
    AgentChangeMode,

    /// Shows the models of the conversation, to choose from.
    #[strum(message = "Agent: Change Model")]
    #[strum(serialize = "agent_change_model")]
    AgentChangeModel,

    /// Shows how much the model can think, to choose from.
    #[strum(message = "Agent: Change Effort")]
    #[strum(serialize = "agent_change_effort")]
    AgentChangeEffort,

    /// Shows the projects and their threads and gives them the keys.
    #[strum(message = "Projects: Focus")]
    #[strum(serialize = "focus_projects")]
    FocusProjects,

    /// Lists the threads of all projects anew.
    #[strum(message = "Projects: Refresh")]
    #[strum(serialize = "refresh_projects")]
    RefreshProjects,

    /// Names the active file, with the lines of the selection, in the message to the agent.
    #[strum(message = "Agent: Add File or Selection")]
    #[strum(serialize = "agent_add_selection")]
    AgentAddSelection,

    /// Stops the turn that runs and sends the first message that waits for its end.
    #[strum(message = "Agent: Send Queued Message Now")]
    #[strum(serialize = "agent_send_queued_now")]
    AgentSendQueuedNow,

    /// Takes the last message that waits back to be written again.
    #[strum(message = "Agent: Edit Queued Message")]
    #[strum(serialize = "agent_edit_queued")]
    AgentEditQueued,

    /// Asks the agent to stop the turn that runs.
    #[strum(message = "Agent: Stop")]
    #[strum(serialize = "agent_stop")]
    AgentStop,

    /// Lets the user write the last message to the agent anew, which goes back for that.
    #[strum(message = "Agent: Edit Last Message")]
    #[strum(serialize = "agent_edit_last_message")]
    AgentEditLastMessage,

    /// Opens or closes the steps of the turn that is looked at in the Agent panel.
    #[strum(message = "Agent: Toggle Steps")]
    #[strum(serialize = "agent_toggle_steps")]
    AgentToggleSteps,

    /// Lists the subagents and commands that run in the background, or closes the list.
    #[strum(message = "Agent: Toggle Background Tasks")]
    #[strum(serialize = "agent_toggle_tasks")]
    AgentToggleTasks,

    /// Shows what the bridge is and offers. It is started when it does not run.
    #[strum(message = "Show Bridge Status")]
    #[strum(serialize = "show_bridge_status")]
    ShowBridgeStatus,

    #[strum(serialize = "export_current_theme_settings")]
    #[strum(message = "Export current settings to a theme file")]
    ExportCurrentThemeSettings,

    #[strum(serialize = "change_file_language")]
    #[strum(message = "Change current file language")]
    ChangeFileLanguage,

    #[strum(serialize = "change_file_line_ending")]
    #[strum(message = "Change current file line ending")]
    ChangeFileLineEnding,

    #[strum(serialize = "next_editor_tab")]
    #[strum(message = "Next Editor Tab")]
    NextEditorTab,

    #[strum(serialize = "previous_editor_tab")]
    #[strum(message = "Previous Editor Tab")]
    PreviousEditorTab,

    #[strum(serialize = "toggle_inlay_hints")]
    #[strum(message = "Toggle Inlay Hints")]
    ToggleInlayHints,

    #[strum(serialize = "show_about")]
    #[strum(message = "About Aigent")]
    ShowAbout,

    #[strum(message = "Save All Files")]
    #[strum(serialize = "save_all")]
    SaveAll,

    #[cfg(target_os = "macos")]
    #[strum(message = "Install Aigent to PATH")]
    #[strum(serialize = "install_to_path")]
    InstallToPATH,

    #[cfg(target_os = "macos")]
    #[strum(message = "Uninstall Aigent from PATH")]
    #[strum(serialize = "uninstall_from_path")]
    UninstallFromPATH,

    #[strum(serialize = "jump_location_backward")]
    JumpLocationBackward,

    #[strum(serialize = "jump_location_forward")]
    JumpLocationForward,

    #[strum(serialize = "jump_location_backward_local")]
    JumpLocationBackwardLocal,

    #[strum(serialize = "jump_location_forward_local")]
    JumpLocationForwardLocal,

    #[strum(message = "Next Error in Workspace")]
    #[strum(serialize = "next_error")]
    NextError,

    #[strum(message = "Previous Error in Workspace")]
    #[strum(serialize = "previous_error")]
    PreviousError,

    #[strum(message = "Diff Files")]
    #[strum(serialize = "diff_files")]
    DiffFiles,

    #[strum(serialize = "quit")]
    #[strum(message = "Quit Editor")]
    Quit,

    #[strum(serialize = "go_to_location")]
    #[strum(message = "Go to Location")]
    GoToLocation,

    #[strum(serialize = "jump_highlight_next")]
    #[strum(message = "Jump to next document highlight")]
    JumpHighlightNext,

    #[strum(serialize = "jump_highlight_prev")]
    #[strum(message = "Jump to previous document highlight")]
    JumpHighlightPrev,
}

#[derive(Clone, Debug)]
pub enum InternalCommand {
    ReloadConfig,
    OpenFile {
        path: PathBuf,
    },
    OpenAndConfirmedFile {
        path: PathBuf,
    },
    OpenFileInNewTab {
        path: PathBuf,
    },
    MakeConfirmed,
    /// Shows the file at `path` beside the one that was at `old` in the last commit.
    OpenFileChanges {
        old: PathBuf,
        path: PathBuf,
    },
    ReloadFileExplorer,
    /// Test whether a file/directory can be created at that path
    TestPathCreation {
        new_path: PathBuf,
    },
    FinishRenamePath {
        current_path: PathBuf,
        new_path: PathBuf,
    },
    FinishNewNode {
        is_dir: bool,
        path: PathBuf,
    },
    FinishDuplicate {
        source: PathBuf,
        path: PathBuf,
    },
    GoToLocation {
        location: EditorLocation,
    },
    JumpToLocation {
        location: EditorLocation,
    },
    PaletteReferences {
        references: Vec<EditorLocation>,
    },
    SaveJumpLocation {
        path: PathBuf,
        offset: usize,
        scroll_offset: Vec2,
    },
    Split {
        direction: SplitDirection,
        editor_tab_id: EditorTabId,
    },
    SplitMove {
        direction: SplitMoveDirection,
        editor_tab_id: EditorTabId,
    },
    SplitExchange {
        editor_tab_id: EditorTabId,
    },
    NewTerminal {
        profile: Option<TerminalProfile>,
    },
    SplitTerminal {
        term_id: TermId,
    },
    SplitTerminalPrevious {
        term_id: TermId,
    },
    SplitTerminalNext {
        term_id: TermId,
    },
    SplitTerminalExchange {
        term_id: TermId,
    },
    EditorTabClose {
        editor_tab_id: EditorTabId,
    },
    EditorTabChildClose {
        editor_tab_id: EditorTabId,
        child: EditorTabChild,
    },
    EditorTabCloseByKind {
        editor_tab_id: EditorTabId,
        child: EditorTabChild,
        kind: TabCloseKind,
    },
    ShowCodeActions {
        offset: usize,
        mouse_click: bool,
        plugin_id: PluginId,
        code_actions: im::Vector<CodeActionOrCommand>,
    },
    RunCodeAction {
        plugin_id: PluginId,
        action: CodeActionOrCommand,
    },
    ApplyWorkspaceEdit {
        edit: WorkspaceEdit,
    },
    RunAndDebug {
        mode: RunDebugMode,
        config: RunDebugConfig,
    },
    StartRename {
        path: PathBuf,
        placeholder: String,
        start: usize,
        position: Position,
    },
    Search {
        pattern: Option<String>,
    },
    FindEditorReceiveChar {
        s: String,
    },
    ReplaceEditorReceiveChar {
        s: String,
    },
    FindEditorCommand {
        command: LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    },
    ReplaceEditorCommand {
        command: LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    },
    FocusEditorTab {
        editor_tab_id: EditorTabId,
    },

    SetColorTheme {
        name: String,
        /// Whether to save the theme to the config file
        save: bool,
    },
    SetIconTheme {
        name: String,
        /// Whether to save the theme to the config file
        save: bool,
    },
    UpdateLogLevel {
        level: tracing_subscriber::filter::LevelFilter,
    },
    OpenWebUri {
        uri: String,
    },
    ShowAlert {
        title: String,
        msg: String,
        buttons: Vec<AlertButton>,
    },
    HideAlert,
    ShowError {
        title: String,
        message: String,
    },
    /// Lapce itself has deleted the file, or the folder with what is in it.
    PathDeleted {
        path: PathBuf,
    },
    SaveScratchDoc {
        /// The editor's `Doc`: its type is defined above this crate, the one that handles the
        /// command takes it back with `downcast`.
        doc: Rc<dyn Any>,
    },
    DapFrameScopes {
        dap_id: DapId,
        frame_id: usize,
    },
    OpenVoltView {
        volt_id: VoltID,
    },
    ResetBlinkCursor,
    OpenDiffFiles {
        left_path: PathBuf,
        right_path: PathBuf,
    },
    ExecuteProcess {
        program: String,
        arguments: Vec<String>,
    },
    ClearTerminalBuffer {
        view_id: ViewId,
        tab_index: usize,
        terminal_index: usize,
    },
    CallHierarchyIncoming {
        item_id: ViewId,
    },
    StopTerminal {
        term_id: TermId,
    },
    RestartTerminal {
        term_id: TermId,
    },
}

#[derive(Clone)]
pub enum WindowCommand {
    SetWorkspace {
        workspace: LapceWorkspace,
    },
    /// Closes the window tab at `index`, or the active one, after a question when an agent works
    /// there. The one with the id `tab` is closed without one.
    CloseWorkspaceTab {
        index: Option<usize>,
        tab: Option<WindowTabId>,
    },
    NewWorkspaceTab {
        workspace: LapceWorkspace,
        end: bool,
    },
    /// Shows the project at `path`: its tab, which is made if it does not run yet.
    ShowProject {
        path: PathBuf,
        then: ShowThread,
    },
    /// Ends what runs in the project at `path` and closes its tab.
    CloseProject {
        path: PathBuf,
    },
    /// Ends the project at `path`, if it runs, and takes it off the list of the projects. Its
    /// files stay.
    RemoveProject {
        path: PathBuf,
    },
    NextWorkspaceTab,
    PreviousWorkspaceTab,
    NewWindow,
    CloseWindow,
}

impl WindowCommand {
    /// What it does, for the journal of errors.
    pub fn told(&self) -> String {
        let folder = |workspace: &LapceWorkspace| match &workspace.path {
            Some(path) => path.display().to_string(),
            None => "no folder".to_string(),
        };
        match self {
            WindowCommand::SetWorkspace { workspace } => {
                format!("open {} in the tab", folder(workspace))
            }
            WindowCommand::CloseWorkspaceTab { index, .. } => match index {
                Some(index) => format!("close the window tab {index}"),
                None => "close the window tab".to_string(),
            },
            WindowCommand::NewWorkspaceTab { workspace, .. } => {
                format!("open {} in a new tab", folder(workspace))
            }
            WindowCommand::ShowProject { path, .. } => {
                format!("show the project {}", path.display())
            }
            WindowCommand::CloseProject { path } => {
                format!("close the project {}", path.display())
            }
            WindowCommand::RemoveProject { path } => {
                format!("remove the project {}", path.display())
            }
            WindowCommand::NextWorkspaceTab => "next window tab".to_string(),
            WindowCommand::PreviousWorkspaceTab => "previous window tab".to_string(),
            WindowCommand::NewWindow => "new window".to_string(),
            WindowCommand::CloseWindow => "close the window".to_string(),
        }
    }
}
