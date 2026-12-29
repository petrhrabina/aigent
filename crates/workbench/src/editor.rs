//! The commands of the editor: which of them has a key, what the palette calls them, and when they
//! have something to do. The editor of the kit handles most of them itself.

use app_state::{AppState, OpenFile};
use domain::Relation;
use gpui_kit::assets::IconName;
use gpui_kit::base::input::{AddCursorAbove, AddCursorBelow};
use gpui_kit::component::input::{
    CopyLineDown, CopyLineUp, DeleteLine, GoToDefinition, Indent, MoveLineDown,
    MoveLineUp, Outdent, Redo, Rename, Replace, Search, SelectAllOccurrences,
    SelectNextOccurrence, ShowCompletions, ShowHover, ShowSignatureHelp,
    ToggleCodeActions, ToggleComments, Undo,
};
use gpui_kit::*;

use crate::Workbench;

actions!(
    aigent,
    [
        /// The palette with the prefix `+`, which is a line of the open file.
        GoToLine,
        /// The palette with the prefix `=`, which is the symbols of the open file.
        GoToSymbol,
        /// The palette with the prefix `%`, which is the symbols of the whole project.
        GoToProjectSymbol,
        FindReferences,
        GoToImplementation,
        GoToTypeDefinition,
        FormatFile,
        FormatSelection,
        /// Hides the lines of the innermost block around the caret.
        Fold,
        Unfold,
        FoldAll,
        UnfoldAll,
    ]
);

/// When a command has something to do.
#[derive(Clone, Copy, PartialEq)]
enum Needs {
    /// A file is open in the selected tab.
    File,
    /// And its text can be changed.
    Edits,
    // A language server of the file can do it. Those that change the text need the edits too.
    Definition,
    Related(Relation),
    Symbols,
    AllSymbols,
    Format,
    FormatSelection,
    Hover,
    Signature,
    Completion,
    Rename,
    Actions,
}

type Command = (&'static str, IconName, Box<dyn Action>, Needs);

/// Those of the palette, by their names there.
fn all() -> [Command; 34] {
    use Needs::{Edits, File};
    [
        ("Find", IconName::Search, Box::new(Search), File),
        (
            "Find and Replace",
            IconName::Replace,
            Box::new(Replace),
            Edits,
        ),
        ("Go to Line", IconName::ArrowRight, Box::new(GoToLine), File),
        ("Undo", IconName::Undo2, Box::new(Undo), Edits),
        ("Redo", IconName::Redo2, Box::new(Redo), Edits),
        (
            "Toggle Comment",
            IconName::MessageSquare,
            Box::new(ToggleComments),
            Edits,
        ),
        (
            "Indent Lines",
            IconName::ArrowRight,
            Box::new(Indent),
            Edits,
        ),
        (
            "Outdent Lines",
            IconName::ArrowLeft,
            Box::new(Outdent),
            Edits,
        ),
        (
            "Move Line Up",
            IconName::ArrowUp,
            Box::new(MoveLineUp),
            Edits,
        ),
        (
            "Move Line Down",
            IconName::ArrowDown,
            Box::new(MoveLineDown),
            Edits,
        ),
        ("Copy Line Up", IconName::Copy, Box::new(CopyLineUp), Edits),
        (
            "Copy Line Down",
            IconName::Copy,
            Box::new(CopyLineDown),
            Edits,
        ),
        ("Delete Line", IconName::X, Box::new(DeleteLine), Edits),
        (
            "Select Next Occurrence",
            IconName::TextSearch,
            Box::new(SelectNextOccurrence),
            File,
        ),
        (
            "Select All Occurrences",
            IconName::TextSearch,
            Box::new(SelectAllOccurrences),
            File,
        ),
        (
            "Add Cursor Above",
            IconName::ArrowUp,
            Box::new(AddCursorAbove),
            File,
        ),
        (
            "Add Cursor Below",
            IconName::ArrowDown,
            Box::new(AddCursorBelow),
            File,
        ),
        ("Fold Block", IconName::Minus, Box::new(Fold), File),
        ("Unfold Block", IconName::Plus, Box::new(Unfold), File),
        ("Fold All", IconName::Minus, Box::new(FoldAll), File),
        ("Unfold All", IconName::Plus, Box::new(UnfoldAll), File),
        (
            "Go to Definition",
            IconName::ArrowRight,
            Box::new(GoToDefinition),
            Needs::Definition,
        ),
        (
            "Find All References",
            IconName::TextSearch,
            Box::new(FindReferences),
            Needs::Related(Relation::References),
        ),
        (
            "Go to Implementation",
            IconName::ArrowRight,
            Box::new(GoToImplementation),
            Needs::Related(Relation::Implementations),
        ),
        (
            "Go to Type Definition",
            IconName::ArrowRight,
            Box::new(GoToTypeDefinition),
            Needs::Related(Relation::Types),
        ),
        (
            "Go to Symbol in File",
            IconName::ArrowRight,
            Box::new(GoToSymbol),
            Needs::Symbols,
        ),
        (
            "Go to Symbol in Project",
            IconName::ArrowRight,
            Box::new(GoToProjectSymbol),
            Needs::AllSymbols,
        ),
        (
            "Format File",
            IconName::Pencil,
            Box::new(FormatFile),
            Needs::Format,
        ),
        (
            "Format Selection",
            IconName::Pencil,
            Box::new(FormatSelection),
            Needs::FormatSelection,
        ),
        (
            "Show Hover",
            IconName::Info,
            Box::new(ShowHover),
            Needs::Hover,
        ),
        (
            "Show Parameters",
            IconName::Info,
            Box::new(ShowSignatureHelp),
            Needs::Signature,
        ),
        (
            "Trigger Completion",
            IconName::TextSearch,
            Box::new(ShowCompletions),
            Needs::Completion,
        ),
        (
            "Rename Symbol",
            IconName::Pencil,
            Box::new(Rename),
            Needs::Rename,
        ),
        (
            "Code Actions",
            IconName::Lightbulb,
            Box::new(ToggleCodeActions),
            Needs::Actions,
        ),
    ]
}

/// The commands for the palette.
pub(crate) fn commands()
-> impl Iterator<Item = (&'static str, IconName, Box<dyn Action>)> {
    all()
        .into_iter()
        .map(|(label, icon, action, _)| (label, icon, action))
}

/// Whether the action has something to do now, `None` when it is not of the editor.
pub(crate) fn is_offered(action: &dyn Action, state: &AppState) -> Option<bool> {
    let mut all = all().into_iter();
    let (.., needs) = all.find(|(.., known, _)| known.partial_eq(action))?;
    let is_open = |it: &&OpenFile| it.document.ready().is_some();
    let file = state.active_file().filter(is_open);
    Some(file.is_some_and(|OpenFile { state, .. }| {
        let can = &state.servers;
        let can_edit = !state.is_read_only;
        match needs {
            Needs::File => true,
            Needs::Edits => can_edit,
            Needs::Definition => can.defines,
            Needs::Related(relation) => can.finds(relation),
            Needs::Symbols => can.lists_symbols,
            Needs::AllSymbols => can.finds_symbols,
            Needs::Format => can.formats && can_edit,
            Needs::FormatSelection => can.formats_ranges && can_edit,
            Needs::Hover => can.hovers,
            Needs::Signature => can.explains_calls,
            Needs::Completion => can.completes && can_edit,
            Needs::Rename => can.renames && can_edit,
            Needs::Actions => can.acts && can_edit,
        }
    }))
}

/// The keys of the old application for what has none in the kit. They hold only in the editor.
pub(crate) fn bind_keys(cx: &mut App) {
    const EDITOR: Option<&str> = Some("Input && mode == editor");
    cx.bind_keys([
        KeyBinding::new("cmd-/", ToggleComments, EDITOR),
        KeyBinding::new("alt-up", MoveLineUp, EDITOR),
        KeyBinding::new("alt-down", MoveLineDown, EDITOR),
        KeyBinding::new("alt-shift-up", CopyLineUp, EDITOR),
        KeyBinding::new("alt-shift-down", CopyLineDown, EDITOR),
        KeyBinding::new("cmd-shift-k", DeleteLine, EDITOR),
        KeyBinding::new("cmd-d", SelectNextOccurrence, EDITOR),
        KeyBinding::new("cmd-shift-l", SelectAllOccurrences, EDITOR),
        KeyBinding::new("cmd-y", Redo, EDITOR),
        // The old application had no key for these.
        KeyBinding::new("cmd-alt-f", Replace, EDITOR),
        KeyBinding::new("cmd-alt-[", Fold, EDITOR),
        KeyBinding::new("cmd-alt-]", Unfold, EDITOR),
        KeyBinding::new("cmd-k cmd-0", FoldAll, EDITOR),
        KeyBinding::new("cmd-k cmd-j", UnfoldAll, EDITOR),
        KeyBinding::new("f12", GoToDefinition, EDITOR),
        KeyBinding::new("shift-f12", FindReferences, EDITOR),
        KeyBinding::new("cmd-f12", GoToImplementation, EDITOR),
        KeyBinding::new("cmd-k cmd-t", GoToTypeDefinition, EDITOR),
        KeyBinding::new("alt-shift-f", FormatFile, EDITOR),
        KeyBinding::new("cmd-k cmd-f", FormatSelection, EDITOR),
        KeyBinding::new("f2", Rename, EDITOR),
        KeyBinding::new("cmd-.", ToggleCodeActions, EDITOR),
        KeyBinding::new("cmd-k cmd-i", ShowHover, EDITOR),
        KeyBinding::new("ctrl-space", ShowCompletions, EDITOR),
        KeyBinding::new("cmd-shift-space", ShowSignatureHelp, EDITOR),
        // From the whole window: the editor gets the focus first.
        KeyBinding::new("cmd-f", Search, None),
        KeyBinding::new("ctrl-g", GoToLine, None),
        KeyBinding::new("cmd-shift-o", GoToSymbol, None),
        // In a terminal the same key opens another one.
        KeyBinding::new("cmd-t", GoToProjectSymbol, None),
    ]);
}

impl Workbench {
    /// Handles the commands of the editor. Those of the kit come here only when the editor has not
    /// the focus, as from the palette that was opened from the sidebar. They are given to it then.
    pub(crate) fn with_editor_actions(&self, root: Div, cx: &Context<Self>) -> Div {
        macro_rules! handed_over {
            ($root:expr, $($action:ty),*) => {{
                let root = $root;
                $(let root = self.on::<$action>(
                    root,
                    |this, window, cx| this.hand_over(<$action>::default(), window, cx),
                    cx,
                );)*
                root
            }};
        }
        macro_rules! of_file_view {
            ($root:expr, $($action:ty => $method:ident),*) => {{
                let root = $root;
                $(let root = self.on::<$action>(
                    root,
                    |this, window, cx| {
                        this.file.update(cx, |file, cx| file.$method(window, cx));
                    },
                    cx,
                );)*
                root
            }};
        }
        let root = handed_over!(
            root,
            Search,
            Replace,
            Undo,
            Redo,
            ToggleComments,
            Indent,
            Outdent,
            MoveLineUp,
            MoveLineDown,
            CopyLineUp,
            CopyLineDown,
            DeleteLine,
            SelectNextOccurrence,
            SelectAllOccurrences,
            AddCursorAbove,
            AddCursorBelow,
            GoToDefinition,
            ShowHover,
            ShowSignatureHelp,
            ShowCompletions,
            Rename,
            ToggleCodeActions
        );
        macro_rules! of_state {
            ($root:expr, $($action:ty => $run:expr),*) => {{
                let root = $root;
                $(let root = self.on::<$action>(
                    root,
                    |this, _, cx| this.state.update(cx, $run),
                    cx,
                );)*
                root
            }};
        }
        let root = of_state!(
            root,
            FindReferences => |state, cx| {
                state.find_related(Relation::References, cx);
            },
            GoToImplementation => |state, cx| {
                state.find_related(Relation::Implementations, cx);
            },
            GoToTypeDefinition => |state, cx| {
                state.find_related(Relation::Types, cx);
            },
            FormatFile => |state, cx| state.format_file(false, cx),
            FormatSelection => |state, cx| state.format_file(true, cx)
        );
        of_file_view!(
            root,
            Fold => fold,
            Unfold => unfold,
            FoldAll => fold_all,
            UnfoldAll => unfold_all
        )
    }

    fn hand_over(
        &mut self,
        action: impl Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file = self.file.read(cx);
        // The editor has had it already and has nothing to do.
        if file.has_focus(window, cx) {
            return;
        }
        self.file.update(cx, |file, cx| file.focus(window, cx));
        if self.file.read(cx).has_focus(window, cx) {
            window.dispatch_action(Box::new(action), cx);
        }
    }
}
