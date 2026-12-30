//! What a key can do in a terminal. The keys themselves are in `defaults/keymap.toml`.

use gpui_kit::actions;

actions!(
    terminal,
    [
        /// A new shell in a tab.
        NewTerminal,
        // A new shell next to the one the user is in, on that side.
        SplitTerminalLeft,
        SplitTerminalRight,
        SplitTerminalUp,
        SplitTerminalDown,
        // Moves the line between two terminals to that side.
        ResizeTerminalLeft,
        ResizeTerminalRight,
        ResizeTerminalUp,
        ResizeTerminalDown,
        /// Shows only the one the user is in, or all of them again.
        ZoomTerminal,
        CloseTerminal,
        NextTerminal,
        PreviousTerminal,
        // Moves the history to where a command begins.
        PreviousPrompt,
        NextPrompt,
        /// Forgets what is on the screen and in the history.
        ClearTerminal,
        SelectAll,
        /// Opens the field with the text to look for.
        SearchTerminal,
        /// Takes the selected text for the one to look for.
        SearchSelection,
        /// The next one is the older one.
        FindNext,
        FindPrevious,
        // The line editor of the shell gets the key that it knows for it.
        WordLeft,
        WordRight,
        LineStart,
        LineEnd,
        DeleteWordLeft,
        DeleteWordRight,
        DeleteToLineStart,
        DeleteToLineEnd,
        // These hold only with the focus in a terminal. The program gets the key when there is nothing to
        // do.
        /// Copies the selected text.
        Copy,
        Paste,
        EndSearch,
        ScrollPageUp,
        ScrollPageDown,
        ScrollToTop,
        ScrollToBottom,
        ExtendSelectionLeft,
        ExtendSelectionRight,
        ExtendSelectionUp,
        ExtendSelectionDown,
    ]
);
