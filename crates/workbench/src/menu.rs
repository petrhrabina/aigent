//! The menu of the application in the bar of macOS. Its items are commands of the window, with the keys that
//! hold now.

use gpui_kit::component::input::{Copy, Cut, Paste, Redo, Search, SelectAll, Undo};
use gpui_kit::{Action, App, Menu, MenuItem, OsAction, SystemMenuType};
use terminal_view::{
    CloseTerminal, NewTerminal, SplitTerminalDown, SplitTerminalRight,
};

use crate::actions::{
    AddWorkspace, CloseTab, CloseWindow, GoBack, GoForward, HideAigent, HideOthers,
    Minimize, NewProject, NewThread, NewWorktree, NextTab, OpenCommands,
    OpenKeymapFile, OpenPalette, OpenPlaces, OpenSettings, OpenTasks, OpenThemes,
    OpenThreads, PreviousTab, Quit, Save, SaveAll, ShowAbout, ShowChanges,
    ShowExplorer, ShowOthers, ShowPages, ShowProblems, ShowSearch, ShowWorkflows,
    ToggleBottom, ToggleFullScreen, ToggleSidebar, ToggleThreadPanel, ZoomIn,
    ZoomOut, ZoomReset, ZoomWindow,
};
use crate::editor::{GoToLine, GoToProjectSymbol, GoToSymbol};

pub(crate) fn set(cx: &App) {
    let item = |name: &'static str, action: Box<dyn Action>| MenuItem::Action {
        name: name.into(),
        action,
        os_action: None,
        checked: false,
        disabled: false,
    };
    let line = MenuItem::separator;
    cx.set_menus([
        Menu::new("Aigent").items([
            item("About Aigent", Box::new(ShowAbout)),
            line(),
            item("Settings…", Box::new(OpenSettings)),
            item("Themes…", Box::new(OpenThemes)),
            item("Open Keymap File", Box::new(OpenKeymapFile)),
            line(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            line(),
            item("Hide Aigent", Box::new(HideAigent)),
            item("Hide Others", Box::new(HideOthers)),
            item("Show All", Box::new(ShowOthers)),
            line(),
            item("Quit Aigent", Box::new(Quit)),
        ]),
        Menu::new("File").items([
            item("New Thread", Box::new(NewThread)),
            item("New Project…", Box::new(NewProject)),
            item("New Worktree…", Box::new(NewWorktree)),
            item("Add Workspace…", Box::new(AddWorkspace)),
            line(),
            item("Go to File…", Box::new(OpenPalette)),
            line(),
            item("Save", Box::new(Save)),
            item("Save All", Box::new(SaveAll)),
            line(),
            item("Close Tab", Box::new(CloseTab)),
            item("Close Window", Box::new(CloseWindow)),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            line(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            line(),
            item("Find", Box::new(Search)),
            item("Search in Files", Box::new(ShowSearch)),
        ]),
        Menu::new("View").items([
            item("All Commands…", Box::new(OpenCommands)),
            line(),
            item("Explorer", Box::new(ShowExplorer)),
            item("Changes", Box::new(ShowChanges)),
            item("Pages", Box::new(ShowPages)),
            item("Workflows", Box::new(ShowWorkflows)),
            item("Problems", Box::new(ShowProblems)),
            line(),
            item("Toggle Sidebar", Box::new(ToggleSidebar)),
            item("Toggle Terminal", Box::new(ToggleBottom)),
            item("Toggle Thread Panel", Box::new(ToggleThreadPanel)),
            line(),
            item("Zoom In", Box::new(ZoomIn)),
            item("Zoom Out", Box::new(ZoomOut)),
            item("Reset Zoom", Box::new(ZoomReset)),
            line(),
            item("Toggle Full Screen", Box::new(ToggleFullScreen)),
        ]),
        Menu::new("Go").items([
            item("Back", Box::new(GoBack)),
            item("Forward", Box::new(GoForward)),
            line(),
            item("Next Tab", Box::new(NextTab)),
            item("Previous Tab", Box::new(PreviousTab)),
            line(),
            item("Go to Line…", Box::new(GoToLine)),
            item("Go to Symbol…", Box::new(GoToSymbol)),
            item("Go to Symbol in Project…", Box::new(GoToProjectSymbol)),
            item("Go to Thread…", Box::new(OpenThreads)),
            item("Go to Workspace…", Box::new(OpenPlaces)),
        ]),
        Menu::new("Terminal").items([
            item("New Terminal", Box::new(NewTerminal)),
            item("Split Right", Box::new(SplitTerminalRight)),
            item("Split Down", Box::new(SplitTerminalDown)),
            item("Close Terminal", Box::new(CloseTerminal)),
            line(),
            item("Run Task…", Box::new(OpenTasks)),
        ]),
        Menu::new("Window").items([
            item("Minimize", Box::new(Minimize)),
            item("Zoom", Box::new(ZoomWindow)),
        ]),
    ]);
}
