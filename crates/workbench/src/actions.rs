//! The commands of the window as actions of GPUI. An action has a key, can be run from the palette
//! and from a button, and `Workbench` handles it. TS: named commands as in VS Code.

use app_state::AppState;
use domain::Feature;
use gpui_kit::*;
use terminal_view::{
    CloseTerminal, NewTerminal, NextTerminal, PreviousTerminal, SplitTerminalDown,
    SplitTerminalRight,
};

use crate::{changes, editor};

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
        OpenSettings,
        OpenThemes,
        OpenExtensions,
    ]
);

/// Whether the action has something to do now. One that has not is not in the palette and its key
/// does nothing.
pub(crate) fn is_offered(action: &dyn Action, state: &AppState) -> bool {
    if let Some(is_offered) = editor::is_offered(action, state) {
        return is_offered;
    }
    if let Some(is_offered) = changes::is_offered(action, state) {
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
        return state.is_bottom_open && state.terminal.is_some();
    }
    if is(&Save) {
        return state.active_file().is_some_and(|it| it.state.can_save());
    }
    if is(&RestartServers) {
        // They run only for the open files.
        return state.offers(Feature::LanguageServers)
            && state.active_file().is_some();
    }
    if is(&SaveAll) {
        return state.has_unsaved_files();
    }
    let needed: [(Feature, &[&dyn Action]); 10] = [
        (
            Feature::Threads,
            &[&NewThread, &OpenThreads, &ToggleThreadPanel],
        ),
        (Feature::Projects, &[&NewProject]),
        (Feature::Terminals, &[&NewTerminal, &ToggleBottom]),
        (Feature::Files, &[&ShowExplorer]),
        (Feature::TextSearch, &[&ShowSearch]),
        (Feature::Changes, &[&ShowChanges]),
        (Feature::LanguageServers, &[&ToggleFormatOnSave]),
        (Feature::Pages, &[&ShowPages]),
        (Feature::Workflows, &[&ShowWorkflows]),
        (
            Feature::Settings,
            &[&OpenSettings, &OpenThemes, &OpenExtensions],
        ),
    ];
    let mut needed = needed.into_iter();
    let needed = needed.find(|(_, actions)| actions.iter().any(|it| is(*it)));
    needed.is_none_or(|(feature, _)| state.offers(feature))
}

/// The default keys. They hold in the whole window, so they have no context.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-p", OpenPalette, None),
        KeyBinding::new("cmd-shift-p", OpenCommands, None),
        KeyBinding::new("ctrl--", GoBack, None),
        KeyBinding::new("ctrl-shift--", GoForward, None),
        KeyBinding::new("cmd-b", ToggleSidebar, None),
        KeyBinding::new("cmd-j", ToggleBottom, None),
        KeyBinding::new("cmd-alt-b", ToggleThreadPanel, None),
        KeyBinding::new("cmd-n", NewThread, None),
        KeyBinding::new("cmd-shift-n", NewProject, None),
        KeyBinding::new("cmd-s", Save, None),
        KeyBinding::new("cmd-alt-s", SaveAll, None),
        KeyBinding::new("cmd-w", CloseTab, None),
        KeyBinding::new("cmd-shift-e", ShowExplorer, None),
        KeyBinding::new("cmd-shift-f", ShowSearch, None),
        KeyBinding::new("ctrl-shift-g", ShowChanges, None),
        KeyBinding::new("cmd-shift-m", ShowProblems, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-k cmd-r", RestartServers, None),
    ]);
    editor::bind_keys(cx);
    changes::bind_keys(cx);
}
