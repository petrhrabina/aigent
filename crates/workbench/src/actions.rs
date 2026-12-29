//! The commands of the window as actions of GPUI. An action has a key, can be run from the palette
//! and from a button, and `Workbench` handles it. TS: named commands as in VS Code.

use gpui_kit::*;

actions!(
    aigent,
    [
        /// The palette in the mode of files.
        OpenPalette,
        /// The palette with the prefix `>`, which is commands.
        OpenCommands,
        /// The palette with the prefix `@`, which is threads, the archived ones too.
        OpenThreads,
        GoBack,
        GoForward,
        ToggleSidebar,
        ToggleBottom,
        ToggleThreadPanel,
        NewThread,
        NewProject,
        NewTerminal,
        CloseTab,
        ShowOverview,
        ShowExplorer,
        ShowSearch,
        ShowChanges,
        ShowPages,
        ShowWorkflows,
        ShowProblems,
        OpenSettings,
        OpenThemes,
        OpenExtensions,
    ]
);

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
        KeyBinding::new("ctrl-shift-`", NewTerminal, None),
        KeyBinding::new("cmd-w", CloseTab, None),
        KeyBinding::new("cmd-shift-e", ShowExplorer, None),
        KeyBinding::new("cmd-shift-f", ShowSearch, None),
        KeyBinding::new("ctrl-shift-g", ShowChanges, None),
        KeyBinding::new("cmd-shift-m", ShowProblems, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
    ]);
}
