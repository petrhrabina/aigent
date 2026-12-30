//! The commands of the window as actions of GPUI. An action has a key, can be run from the palette
//! and from a button, and `Workbench` handles it. TS: named commands as in VS Code. The default keys
//! are in `defaults/keymap.toml`, see `keymap`.

use app_state::AppState;
use domain::Feature;
use gpui_kit::assets::IconName;
use gpui_kit::{Action, App, actions};
use terminal_view::{
    CloseTerminal, NewTerminal, NextTerminal, PreviousTerminal, SplitTerminalDown,
    SplitTerminalRight,
};

use crate::changes::{self, Command};
use crate::editor;

actions!(
    aigent,
    [
        /// The palette in the mode of files, or of commands while the backend finds no files.
        OpenPalette,
        /// The palette with the prefix `>`, which is commands.
        OpenCommands,
        /// The palette with the prefix `@`, which is threads, the archived ones too.
        OpenThreads,
        /// The palette with the prefix `:`, which is projects and workspaces.
        OpenPlaces,
        /// Lets the user choose a folder and adds it to the workspaces.
        AddWorkspace,
        // These four are about the selected workspace.
        RenameWorkspace,
        /// Takes it out of the list, its folder stays.
        RemoveWorkspace,
        MoveWorkspaceUp,
        MoveWorkspaceDown,
        GoBack,
        GoForward,
        ToggleSidebar,
        ToggleBottom,
        ToggleThreadPanel,
        NewThread,
        NewProject,
        /// Saves the file of the selected tab.
        Save,
        SaveAll,
        CloseTab,
        ShowOverview,
        ShowExplorer,
        ShowSearch,
        ShowChanges,
        ShowPages,
        ShowWorkflows,
        ShowProblems,
        /// Ends the language servers of the folder and starts them again.
        RestartServers,
        /// Whether each save formats the file first.
        ToggleFormatOnSave,
        /// The settings in the center of the window.
        OpenSettings,
        /// The file `settings.toml` in the editor.
        OpenSettingsFile,
        /// The file `keymap.toml` in the editor.
        OpenKeymapFile,
        /// The palette with the prefix `*`, which is themes.
        OpenThemes,
        ShowThemesFolder,
        /// All the letters larger by a tenth.
        ZoomIn,
        ZoomOut,
        ZoomReset,
        /// To the next tab of the center, the page is one of them.
        NextTab,
        PreviousTab,
        /// Gives the keys to the editor of the open file.
        FocusEditor,
        /// The file of the selected tab.
        ShowInFinder,
        CopyPath,
        /// Ends the answer in the open thread.
        StopThread,
        /// The palette with the prefix `/`, which is tasks.
        OpenTasks,
        /// The palette with the prefix `?`, which is its modes.
        OpenHelp,
        ShowLog,
        ShowAbout,
        // What each application of macOS has in its menu.
        HideAigent,
        HideOthers,
        ShowOthers,
        Minimize,
        ZoomWindow,
        ToggleFullScreen,
        CloseWindow,
        /// Asks about what would be lost first.
        Quit,
    ]
);

/// All that the palette has. Each of them can have a key.
#[expect(
    clippy::too_many_lines,
    reason = "it is a table, one row for each command"
)]
pub(crate) fn commands() -> Vec<Command> {
    let own: Vec<Command> = vec![
        ("New Thread", IconName::Plus, Box::new(NewThread)),
        ("New Project", IconName::Layers, Box::new(NewProject)),
        (
            "New Terminal",
            IconName::SquareTerminal,
            Box::new(NewTerminal),
        ),
        (
            "Split Terminal Right",
            IconName::SquareSplitHorizontal,
            Box::new(SplitTerminalRight),
        ),
        (
            "Split Terminal Down",
            IconName::SquareSplitVertical,
            Box::new(SplitTerminalDown),
        ),
        (
            "Next Terminal",
            IconName::ArrowRight,
            Box::new(NextTerminal),
        ),
        (
            "Previous Terminal",
            IconName::ArrowLeft,
            Box::new(PreviousTerminal),
        ),
        ("Close Terminal", IconName::X, Box::new(CloseTerminal)),
        (
            "Show Overview",
            IconName::LayoutDashboard,
            Box::new(ShowOverview),
        ),
        ("Show Explorer", IconName::Folder, Box::new(ShowExplorer)),
        ("Search in Files", IconName::Search, Box::new(ShowSearch)),
        ("Show Changes", IconName::GitCompare, Box::new(ShowChanges)),
        ("Show Pages", IconName::BookOpen, Box::new(ShowPages)),
        (
            "Show Workflows",
            IconName::Workflow,
            Box::new(ShowWorkflows),
        ),
        (
            "Show Problems",
            IconName::TriangleAlert,
            Box::new(ShowProblems),
        ),
        (
            "Restart Language Servers",
            IconName::RotateCw,
            Box::new(RestartServers),
        ),
        (
            "Toggle Format on Save",
            IconName::Save,
            Box::new(ToggleFormatOnSave),
        ),
        (
            "Toggle Sidebar",
            IconName::PanelLeft,
            Box::new(ToggleSidebar),
        ),
        (
            "Toggle Terminal",
            IconName::PanelBottom,
            Box::new(ToggleBottom),
        ),
        (
            "Toggle Thread Panel",
            IconName::PanelRight,
            Box::new(ToggleThreadPanel),
        ),
        (
            "Go to Workspace",
            IconName::FolderGit2,
            Box::new(OpenPlaces),
        ),
        (
            "Add Workspace",
            IconName::FolderPlus,
            Box::new(AddWorkspace),
        ),
        (
            "Rename Workspace",
            IconName::Pencil,
            Box::new(RenameWorkspace),
        ),
        (
            "Remove Workspace from the List",
            IconName::Minus,
            Box::new(RemoveWorkspace),
        ),
        (
            "Move Workspace Up",
            IconName::ArrowUp,
            Box::new(MoveWorkspaceUp),
        ),
        (
            "Move Workspace Down",
            IconName::ArrowDown,
            Box::new(MoveWorkspaceDown),
        ),
        ("Save File", IconName::Save, Box::new(Save)),
        ("Save All Files", IconName::SaveAll, Box::new(SaveAll)),
        ("Close Tab", IconName::X, Box::new(CloseTab)),
        ("Go to File", IconName::File, Box::new(OpenPalette)),
        (
            "Go to Thread",
            IconName::MessagesSquare,
            Box::new(OpenThreads),
        ),
        ("Go Back", IconName::ArrowLeft, Box::new(GoBack)),
        ("Go Forward", IconName::ArrowRight, Box::new(GoForward)),
        ("Open Settings", IconName::Settings, Box::new(OpenSettings)),
        ("Change Theme", IconName::Palette, Box::new(OpenThemes)),
        (
            "Open Settings File",
            IconName::FileCog,
            Box::new(OpenSettingsFile),
        ),
        (
            "Open Keymap File",
            IconName::Keyboard,
            Box::new(OpenKeymapFile),
        ),
        (
            "Show Themes Folder in Finder",
            IconName::FolderOpen,
            Box::new(ShowThemesFolder),
        ),
        ("Zoom In", IconName::ZoomIn, Box::new(ZoomIn)),
        ("Zoom Out", IconName::ZoomOut, Box::new(ZoomOut)),
        ("Reset Zoom", IconName::Search, Box::new(ZoomReset)),
        ("Next Tab", IconName::ArrowRight, Box::new(NextTab)),
        ("Previous Tab", IconName::ArrowLeft, Box::new(PreviousTab)),
        ("Go to Editor", IconName::FilePen, Box::new(FocusEditor)),
        (
            "Show File in Finder",
            IconName::FolderOpen,
            Box::new(ShowInFinder),
        ),
        ("Copy Path of File", IconName::Copy, Box::new(CopyPath)),
        ("Stop Claude", IconName::CircleStop, Box::new(StopThread)),
        ("Run Task", IconName::Play, Box::new(OpenTasks)),
        ("Show Palette Modes", IconName::Search, Box::new(OpenHelp)),
        (
            "Show Log in Finder",
            IconName::ScrollText,
            Box::new(ShowLog),
        ),
        ("Minimize Window", IconName::Minimize, Box::new(Minimize)),
        (
            "Toggle Full Screen",
            IconName::Maximize,
            Box::new(ToggleFullScreen),
        ),
        ("Close Window", IconName::X, Box::new(CloseWindow)),
        ("About Aigent", IconName::Info, Box::new(ShowAbout)),
        ("Quit Aigent", IconName::Power, Box::new(Quit)),
    ];
    let of_files = editor::commands().chain(changes::commands());
    own.into_iter().chain(of_files).collect()
}

/// Whether the action has something to do now. One that has not is not in the palette and its key
/// does nothing.
pub(crate) fn is_offered(action: &dyn Action, state: &AppState, cx: &App) -> bool {
    if let Some(is_offered) = editor::is_offered(action, state) {
        return is_offered;
    }
    if let Some(is_offered) = changes::is_offered(action, state, cx) {
        return is_offered;
    }
    let is = |other: &dyn Action| action.partial_eq(other);
    let workspace = state.workspace.as_ref().map(|it| &it.id);
    let can_move = |is_up| {
        workspace.is_some_and(|it| state.workspace_neighbour(it, is_up).is_some())
    };
    if is(&MoveWorkspaceUp) {
        return can_move(true);
    }
    if is(&MoveWorkspaceDown) {
        return can_move(false);
    }
    if is(&RenameWorkspace) || is(&RemoveWorkspace) {
        return workspace.is_some();
    }
    if is(&GoBack) {
        return !state.back.is_empty();
    }
    if is(&GoForward) {
        return !state.forward.is_empty();
    }
    if is(&CloseTab) {
        return state.tab.is_some();
    }
    let of_terminal: [&dyn Action; 5] = [
        &SplitTerminalRight,
        &SplitTerminalDown,
        &CloseTerminal,
        &NextTerminal,
        &PreviousTerminal,
    ];
    if of_terminal.iter().any(|it| is(*it)) {
        return state.is_bottom_open && state.selected_terminal(cx).is_some();
    }
    if is(&Save) {
        return state.can_save();
    }
    if is(&RestartServers) {
        // They run only for the open files.
        return state.offers(Feature::LanguageServers)
            && state.active_file().is_some();
    }
    if is(&SaveAll) {
        return state.has_unsaved_files();
    }
    if is(&NextTab) || is(&PreviousTab) {
        return !state.tabs.is_empty();
    }
    if is(&FocusEditor) {
        return state.active_file().is_some();
    }
    if is(&ShowInFinder) || is(&CopyPath) {
        return state.active_path().is_some();
    }
    if is(&StopThread) {
        return state.working_thread().is_some();
    }
    if is(&ShowChanges) {
        return state.offers_changes();
    }
    if is(&OpenTasks) {
        return state.offers_tasks();
    }
    if is(&ShowSearch) {
        return state.offers_search();
    }
    if is(&NewTerminal) || is(&ToggleBottom) {
        return state.offers_terminals();
    }
    let needed: [(Feature, &[&dyn Action]); 6] = [
        (
            Feature::Threads,
            &[&NewThread, &OpenThreads, &ToggleThreadPanel],
        ),
        (Feature::Projects, &[&NewProject]),
        (Feature::Files, &[&ShowExplorer]),
        (Feature::Pages, &[&ShowPages]),
        (Feature::Workflows, &[&ShowWorkflows]),
        (
            Feature::Settings,
            &[
                &ToggleFormatOnSave,
                &OpenSettings,
                &OpenSettingsFile,
                &OpenKeymapFile,
                &OpenThemes,
                &ShowThemesFolder,
                &ZoomIn,
                &ZoomOut,
                &ZoomReset,
            ],
        ),
    ];
    let mut needed = needed.into_iter();
    let needed = needed.find(|(_, actions)| actions.iter().any(|it| is(*it)));
    needed.is_none_or(|(feature, _)| state.offers(feature))
}

/// Handles what is of the whole application and has to work without a window in sight too.
pub(crate) fn init(cx: &mut App) {
    cx.on_action(|_: &HideAigent, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowOthers, cx| cx.unhide_other_apps());
    // The window takes its place once it is open, and asks about what would be lost.
    cx.on_action(|_: &Quit, cx| cx.quit());
}
