//! The commands over the terminals.

use gpui_kit::assets::IconName;
use gpui_kit::component::Placement;
use gpui_kit::{Action, App, Context, Div, Window};
use terminal_view::{
    Act, ClearTerminal, CloseTerminal, DeleteToLineEnd, DeleteToLineStart,
    DeleteWordLeft, DeleteWordRight, FindNext, FindPrevious, LineEnd, LineStart,
    NewTerminal, NextPrompt, NextTerminal, PreviousPrompt, PreviousTerminal,
    ResizeTerminalDown, ResizeTerminalLeft, ResizeTerminalRight, ResizeTerminalUp,
    SearchSelection, SearchTerminal, SelectAll, SplitTerminalDown,
    SplitTerminalLeft, SplitTerminalRight, SplitTerminalUp, TerminalPanels,
    WordLeft, WordRight, ZoomTerminal,
};
use window::WindowState;

use crate::Workbench;
use crate::changes::Command;

/// Those of the palette, by their names there.
#[expect(
    clippy::too_many_lines,
    reason = "it is a table, one row for each command"
)]
pub(crate) fn commands() -> Vec<Command> {
    vec![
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
            "Split Terminal Left",
            IconName::SquareSplitHorizontal,
            Box::new(SplitTerminalLeft),
        ),
        (
            "Split Terminal Up",
            IconName::SquareSplitVertical,
            Box::new(SplitTerminalUp),
        ),
        (
            "Move Terminal Split Left",
            IconName::ArrowLeft,
            Box::new(ResizeTerminalLeft),
        ),
        (
            "Move Terminal Split Right",
            IconName::ArrowRight,
            Box::new(ResizeTerminalRight),
        ),
        (
            "Move Terminal Split Up",
            IconName::ArrowUp,
            Box::new(ResizeTerminalUp),
        ),
        (
            "Move Terminal Split Down",
            IconName::ArrowDown,
            Box::new(ResizeTerminalDown),
        ),
        ("Zoom Terminal", IconName::Maximize, Box::new(ZoomTerminal)),
        (
            "Previous Command in Terminal",
            IconName::ArrowUp,
            Box::new(PreviousPrompt),
        ),
        (
            "Next Command in Terminal",
            IconName::ArrowDown,
            Box::new(NextPrompt),
        ),
        (
            "Search in Terminal",
            IconName::Search,
            Box::new(SearchTerminal),
        ),
        (
            "Search for Selection in Terminal",
            IconName::Search,
            Box::new(SearchSelection),
        ),
        (
            "Next Match in Terminal",
            IconName::ArrowUp,
            Box::new(FindNext),
        ),
        (
            "Previous Match in Terminal",
            IconName::ArrowDown,
            Box::new(FindPrevious),
        ),
        ("Clear Terminal", IconName::X, Box::new(ClearTerminal)),
        (
            "Select All in Terminal",
            IconName::SquareTerminal,
            Box::new(SelectAll),
        ),
        (
            "Word Left in Terminal",
            IconName::ArrowLeft,
            Box::new(WordLeft),
        ),
        (
            "Word Right in Terminal",
            IconName::ArrowRight,
            Box::new(WordRight),
        ),
        (
            "Line Start in Terminal",
            IconName::ArrowLeft,
            Box::new(LineStart),
        ),
        (
            "Line End in Terminal",
            IconName::ArrowRight,
            Box::new(LineEnd),
        ),
        (
            "Delete Word Left in Terminal",
            IconName::Minus,
            Box::new(DeleteWordLeft),
        ),
        (
            "Delete Word Right in Terminal",
            IconName::Minus,
            Box::new(DeleteWordRight),
        ),
        (
            "Delete to Line Start in Terminal",
            IconName::Minus,
            Box::new(DeleteToLineStart),
        ),
        (
            "Delete to Line End in Terminal",
            IconName::Minus,
            Box::new(DeleteToLineEnd),
        ),
    ]
}

/// Whether the action has something to do now, `None` when it is not one of these.
pub(crate) fn is_offered(
    action: &dyn Action,
    state: &WindowState,
    cx: &App,
) -> Option<bool> {
    if action.partial_eq(&NewTerminal) {
        return Some(state.offers_terminals());
    }
    is_of_terminal(action)
        .then(|| state.is_bottom_seen(cx) && state.selected_terminal(cx).is_some())
}

/// Whether it does something with the terminal the user is in.
fn is_of_terminal(action: &dyn Action) -> bool {
    let of_terminal: [&dyn Action; 28] = [
        &ClearTerminal,
        &CloseTerminal,
        &DeleteToLineEnd,
        &DeleteToLineStart,
        &DeleteWordLeft,
        &DeleteWordRight,
        &FindNext,
        &FindPrevious,
        &LineEnd,
        &LineStart,
        &NextPrompt,
        &NextTerminal,
        &PreviousPrompt,
        &PreviousTerminal,
        &ResizeTerminalDown,
        &ResizeTerminalLeft,
        &ResizeTerminalRight,
        &ResizeTerminalUp,
        &SearchSelection,
        &SearchTerminal,
        &SelectAll,
        &SplitTerminalDown,
        &SplitTerminalLeft,
        &SplitTerminalRight,
        &SplitTerminalUp,
        &WordLeft,
        &WordRight,
        &ZoomTerminal,
    ];
    of_terminal.iter().any(|it| action.partial_eq(*it))
}

impl Workbench {
    /// Handles an action of the terminals, which know where the user is among them.
    fn on_terminals<A: Action + Default>(
        &self,
        root: Div,
        run: fn(&mut TerminalPanels, &mut Window, &mut Context<TerminalPanels>),
        cx: &Context<Self>,
    ) -> Div {
        let act =
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.terminals
                    .clone()
                    .update(cx, |it, cx| run(it, window, cx));
            };
        self.on::<A>(root, act, cx)
    }

    pub(crate) fn with_terminal_actions(
        &self,
        root: Div,
        cx: &Context<Self>,
    ) -> Div {
        // An action that only calls a method of the panel.
        macro_rules! panel_action {
            ($root:expr, $action:ty, |$it:ident, $window:ident, $cx:ident| $call:expr) => {
                self.on_terminals::<$action>($root, |$it, $window, $cx| $call, cx)
            };
        }
        let root = panel_action!(root, NewTerminal, |it, window, cx| it
            .open(None, window, cx));
        let root = panel_action!(root, SplitTerminalLeft, |it, window, cx| it.open(
            Some(Placement::Left),
            window,
            cx
        ));
        let root = panel_action!(root, SplitTerminalRight, |it, window, cx| it
            .open(Some(Placement::Right), window, cx));
        let root = panel_action!(root, SplitTerminalUp, |it, window, cx| it.open(
            Some(Placement::Top),
            window,
            cx
        ));
        let root = panel_action!(root, SplitTerminalDown, |it, window, cx| it.open(
            Some(Placement::Bottom),
            window,
            cx
        ));
        let root = panel_action!(root, ResizeTerminalLeft, |it, window, cx| it
            .resize(Placement::Left, window, cx));
        let root = panel_action!(root, ResizeTerminalRight, |it, window, cx| it
            .resize(Placement::Right, window, cx));
        let root = panel_action!(root, ResizeTerminalUp, |it, window, cx| it
            .resize(Placement::Top, window, cx));
        let root = panel_action!(root, ResizeTerminalDown, |it, window, cx| it
            .resize(Placement::Bottom, window, cx));
        let root =
            panel_action!(root, ZoomTerminal, |it, window, cx| it.zoom(window, cx));
        let root = panel_action!(root, NextTerminal, |it, window, cx| it
            .step(true, window, cx));
        let root = panel_action!(root, PreviousTerminal, |it, window, cx| it
            .step(false, window, cx));
        let root = self.with_acts_in_terminal(root, cx);
        self.on::<CloseTerminal>(
            root,
            |this, _, cx| {
                this.state.update(cx, |state, cx| {
                    if let Some(terminal) = state.selected_terminal(cx) {
                        state.close_terminal(terminal, cx);
                    }
                });
            },
            cx,
        )
    }

    /// Handles what is done in the terminal the user is in. The texts are what the line editor of a shell
    /// knows, by word with option and to the end of the line with command as in each text field of macOS.
    fn with_acts_in_terminal(&self, root: Div, cx: &Context<Self>) -> Div {
        macro_rules! act {
            ($root:expr, $action:ty, $act:expr) => {
                self.on_terminals::<$action>(
                    $root,
                    |it, window, cx| it.act($act, window, cx),
                    cx,
                )
            };
        }
        let root = act!(root, PreviousPrompt, Act::GoToPrompt(-1));
        let root = act!(root, NextPrompt, Act::GoToPrompt(1));
        let root = act!(root, SearchTerminal, Act::Search);
        let root = act!(root, SearchSelection, Act::SearchSelection);
        let root = act!(root, FindNext, Act::Find(true));
        let root = act!(root, FindPrevious, Act::Find(false));
        let root = act!(root, ClearTerminal, Act::Clear);
        let root = act!(root, SelectAll, Act::SelectAll);
        let root = act!(root, WordLeft, Act::Write(b"\x1bb"));
        let root = act!(root, WordRight, Act::Write(b"\x1bf"));
        let root = act!(root, LineStart, Act::Write(b"\x01"));
        let root = act!(root, LineEnd, Act::Write(b"\x05"));
        let root = act!(root, DeleteWordLeft, Act::Write(b"\x1b\x7f"));
        let root = act!(root, DeleteWordRight, Act::Write(b"\x1bd"));
        let root = act!(root, DeleteToLineStart, Act::Write(b"\x15"));
        act!(root, DeleteToLineEnd, Act::Write(b"\x0b"))
    }
}
