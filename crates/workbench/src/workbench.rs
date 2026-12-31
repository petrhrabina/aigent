//! The window of the application: the title bar, the sidebar, the center with tabs, the bottom
//! panel, the panel of a thread and the status bar.

pub mod actions;
mod center;
pub mod changes;
pub mod editor;
mod keymap;
mod menu;
mod notices;
mod open_page;
mod palette;
mod panels;
mod place;
mod question;
mod setup;
mod status_bar;
mod thread_panel;
mod title_bar;

use lsp::SymbolsOf;
use std::rc::Rc;
use std::time::Duration;

use diff_view::DiffView;
use document_view::DocumentView;
use gpui_kit::base::cached_unless_a11y;
use gpui_kit::component::{
    ActiveTheme, Placement, Theme, WindowExt,
    command::CommandState,
    dialog::DialogId,
    h_flex,
    input::CursorBlink,
    notification::Notification,
    resizable::{ResizableState, h_resizable, resizable_panel, v_resizable},
    sidebar::COLLAPSED_WIDTH,
    v_flex,
};
use gpui_kit::{
    Action, AnyElement, App, AppContext, Context, Div, Entity, FocusHandle,
    InteractiveElement, IntoElement, ParentElement, Pixels, Render, ScrollHandle,
    StyleRefinement, Styled, Task, Window, div, px,
};
use lsp_view::ProblemsView;
use overview::Overview;
use project_view::ProjectView;
use settings_view::SettingsView;
use sidebar::SidebarPanel;
use terminal_view::{
    Act, ClearTerminal, CloseTerminal, DeleteToLineEnd, DeleteToLineStart,
    DeleteWordLeft, DeleteWordRight, FindNext, FindPrevious, LineEnd, LineStart,
    NewTerminal, NextPrompt, NextTerminal, PreviousPrompt, PreviousTerminal,
    ResizeTerminalDown, ResizeTerminalLeft, ResizeTerminalRight, ResizeTerminalUp,
    SearchSelection, SearchTerminal, SelectAll, SplitTerminalDown,
    SplitTerminalLeft, SplitTerminalRight, SplitTerminalUp, TerminalPanels,
    WordLeft, WordRight, ZoomTerminal,
};
use thread::ThreadId;
use thread_view::ThreadView;
use window::{
    CloseWindow, Notice, NoticeLevel, Panel, PanelSizes, Question, StartAsked,
    ThrowAway, WindowState, update,
};
use workflow_view::{WorkflowEditor, WorkflowView};
use workspace::WorkspaceId;

use actions::{
    AddWorkspace, CloseTab, GoBack, GoForward, MoveWorkspaceDown, MoveWorkspaceUp,
    NewProject, NewThread, OpenCommands, OpenHelp, OpenPalette, OpenPlaces,
    OpenTasks, OpenThemes, OpenThreads, RemoveWorkspace, RenameWorkspace,
    RestartServers, Save, SaveAll, ShowChanges, ShowExplorer, ShowOverview,
    ShowPages, ShowProblems, ShowSearch, ShowWorkflows, ToggleBottom,
    ToggleFormatOnSave, ToggleSidebar, ToggleThreadPanel, is_offered,
};
use editor::{GoToLine, GoToProjectSymbol, GoToSymbol};
use palette::{Mode, Palette};

pub use setup::{command_keys, set_version};
pub use title_bar::window_options;

/// The default height of the bottom panel and the default width of the panel of a thread.
const BOTTOM_HEIGHT: Pixels = px(260.);
const THREAD_WIDTH: Pixels = px(480.);

/// The options below the message would not fit into a narrower panel of a thread, a wider one would
/// leave no place for the center.
const THREAD_WIDTHS: std::ops::Range<Pixels> = px(360.)..px(900.);

/// How long the palette waits for the next letter before it searches for a text.
const SEARCH_DELAY: Duration = Duration::from_millis(200);

/// How long the caret blinks after the last key. Each blink draws the window, which is to be still
/// at rest.
const BLINKING: Duration = Duration::from_secs(10);

/// How long the kit moves the width of the sidebar after it was collapsed or opened, with a reserve.
const SIDEBAR_MOVES: Duration = Duration::from_millis(400);

/// A view that is drawn as it was the last time, until it says by `notify` that it has changed. A change
/// of one view builds all the views around it, so without this each letter of a terminal would build
/// the sidebar, the center and the thread again. The view has to fill its place: it is not asked how
/// large it is.
pub(crate) fn kept<V: Render>(view: &Entity<V>, window: &Window) -> AnyElement {
    let whole = StyleRefinement::default().size_full();
    cached_unless_a11y(view.clone().into(), whole, window)
}

/// Binds the default keys, makes the menu of the application and stills the caret. Is called once at the
/// start, after `ui::init`.
pub fn init(cx: &mut App) {
    actions::init(cx);
    keymap::init(cx);
    let blink = CursorBlink::default().with_idle_timeout(BLINKING);
    Theme::update(cx, |theme| theme.cursor_blink = blink);
}

/// The whole window. The sidebar and the pages do not know about each other, only `WindowState` joins
/// them.
pub struct Workbench {
    state: Entity<WindowState>,
    focus: FocusHandle,
    sidebar: Entity<SidebarPanel>,
    overview: Entity<Overview>,
    project: Entity<ProjectView>,
    page: open_page::OpenPage,
    thread: Entity<ThreadView>,
    workflow: Entity<WorkflowView>,
    workflow_editor: Entity<WorkflowEditor>,
    file: Entity<DocumentView>,
    diff: Entity<DiffView>,
    terminals: Entity<TerminalPanels>,
    problems: Entity<ProblemsView>,
    settings: Entity<SettingsView>,
    setup: setup::Setup,
    /// The open palette. A new one each time it opens, so that it begins with an empty query.
    palette: Option<Entity<CommandState>>,
    /// What had the focus before the palette, such as the editor. It gets it back.
    focus_before: Option<FocusHandle>,
    /// The wait of the palette for the next letter, a new one takes its place and that ends it.
    palette_search: Option<Task<()>>,
    /// The palette is in the mode of threads.
    has_threads: bool,
    /// The question that is shown, and its dialog.
    question: Option<(Question, DialogId)>,
    /// The same of the question before changes are thrown away.
    throwing_away: Option<(ThrowAway, DialogId)>,
    /// The scroll of the tabs of threads in the status bar.
    thread_scroll: ScrollHandle,
    /// For which thread and for how many tabs the bar was scrolled the last time.
    revealed: (Option<ThreadId>, usize),
    is_sidebar_collapsed: bool,
    /// The wait until the width of the sidebar is still again.
    sidebar_moving: Option<Task<()>>,
}

impl Workbench {
    pub fn new(
        state: Entity<WindowState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&state, window, |this, state, window, cx| {
            this.follow_settings(cx);
            this.page.follow(&state, window, cx);
            this.ask(window, cx);
            this.ask_to_throw_away(window, cx);
            let is_collapsed = state.read(cx).is_sidebar_collapsed;
            if std::mem::replace(&mut this.is_sidebar_collapsed, is_collapsed)
                != is_collapsed
            {
                this.move_sidebar(cx);
            }
            // The keys of the window hold only with the focus in what is drawn. It is not looked at in
            // `render`, which would then be repeated with each output of a hidden terminal.
            if !is_bottom_seen(this.state.read(cx))
                && this.terminals.read(cx).has_focus(window, cx)
            {
                this.focus.focus(window, cx);
            }
            cx.notify();
        })
        .detach();
        window.on_window_should_close(cx, {
            let state = state.clone();
            move |_, cx| state.update(cx, WindowState::close_window)
        });
        cx.subscribe_in(&state, window, |_, _, _: &CloseWindow, window, _| {
            window.remove_window();
        })
        .detach();
        cx.subscribe_in(&state, window, |_, _, notice: &Notice, window, cx| {
            window.push_notification(notification(notice), cx);
        })
        .detach();
        cx.subscribe_in(
            &state,
            window,
            |_, state, asked: &StartAsked, window, cx| {
                workflow_view::open_start(state.clone(), &asked.0, window, cx);
            },
        )
        .detach();
        cx.observe_window_bounds(window, |this, window, cx| {
            let place = place::place_of(window, cx);
            this.state
                .update(cx, |state, cx| state.set_place(place, cx));
        })
        .detach();

        Self::follow_notices(&state, window, cx);

        let file = cx.new(|cx| DocumentView::new(state.clone(), window, cx));
        // The status bar shows the cursor of the editor.
        cx.observe(&file, |_, _, cx| cx.notify()).detach();
        // The keys of the window and the palette need the focus inside of the window from the
        // start.
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let commands = setup::command_keys;
        let plugins = state.read(cx).plugins().cloned();
        let settings = cx.new(|cx| {
            SettingsView::new(state.clone(), plugins, commands, window, cx)
        });
        let changes = panels::changes(&state, window, cx);
        let mut this = Self {
            focus,
            sidebar: cx
                .new(|cx| SidebarPanel::new(state.clone(), changes, window, cx)),
            overview: cx.new(|cx| Overview::new(state.clone(), cx)),
            project: cx.new(|cx| ProjectView::new(state.clone(), cx)),
            page: open_page::OpenPage::default(),
            thread: cx.new(|cx| ThreadView::new(state.clone(), window, cx)),
            workflow: cx.new(|cx| WorkflowView::new(state.clone(), cx)),
            workflow_editor: cx
                .new(|cx| WorkflowEditor::new(state.clone(), window, cx)),
            file,
            diff: cx.new(|cx| DiffView::new(state.clone(), cx)),
            terminals: cx.new(|cx| TerminalPanels::new(state.clone(), window, cx)),
            problems: cx.new(|cx| ProblemsView::new(state.clone(), window, cx)),
            settings,
            setup: setup::Setup::default(),
            palette: None,
            focus_before: None,
            palette_search: None,
            has_threads: false,
            question: None,
            throwing_away: None,
            thread_scroll: ScrollHandle::new(),
            revealed: (None, 0),
            is_sidebar_collapsed: state.read(cx).is_sidebar_collapsed,
            sidebar_moving: None,
            state,
        };
        this.set_up(window, cx);
        this
    }

    /// The kit moves the width of the sidebar for a while, and a kept view has the width it is given. So
    /// it is not kept until it is still.
    fn move_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_moving = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SIDEBAR_MOVES).await;
            let ended = this.update(cx, |this, cx| {
                this.sidebar_moving = None;
                cx.notify();
            });
            if ended.is_err() {
                tracing::debug!("the window was closed while its sidebar moved");
            }
        }));
    }

    fn sidebar(&self, window: &Window) -> AnyElement {
        if self.sidebar_moving.is_some() {
            return self.sidebar.clone().into_any_element();
        }
        let width = if self.is_sidebar_collapsed {
            COLLAPSED_WIDTH
        } else {
            sidebar::WIDTH
        };
        let place = StyleRefinement::default().w(width).h_full().flex_shrink_0();
        cached_unless_a11y(self.sidebar.clone().into(), place, window)
    }

    /// Opens the palette, `prefix` selects a mode in it at once.
    fn open_palette(
        &mut self,
        prefix: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.read(cx).note("open palette", prefix);
        if self.palette.is_none() {
            self.focus_before = window.focused(cx);
        }
        let palette = cx.new(|cx| CommandState::new(window, cx));
        palette.update(cx, |palette, cx| {
            palette.set_query(prefix, window, cx);
            palette.focus(window, cx);
        });
        self.palette = Some(palette);
        self.palette_threads(prefix, cx);
        self.palette_files(prefix, cx);
        self.palette_symbols(prefix, cx);
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            self.palette_search = None;
            self.has_threads = false;
            self.end_preview(cx);
            self.state.update(cx, |state, cx| {
                state.stop_finding_symbols(cx);
                state.leave_search(cx);
            });
            // The keys of the window hold only with the focus inside of the window.
            let focus = self.focus_before.take();
            focus.as_ref().unwrap_or(&self.focus).focus(window, cx);
            cx.notify();
        }
    }

    /// The query of the palette has changed. The files are matched at once, a search for a text
    /// waits for the next letter.
    fn palette_changed(&mut self, query: &str, cx: &mut Context<Self>) {
        let (mode, _) = Mode::of(query, self.state.read(cx), cx);
        self.palette_threads(query, cx);
        self.palette_files(query, cx);
        self.palette_symbols(query, cx);
        let palette = Palette::new(self.state.read(cx), query, None, cx);
        match palette.first_theme().cloned() {
            Some(row) => self.preview_theme(&row, cx),
            None => self.end_preview(cx),
        }
        self.palette_search = (mode == Mode::Text).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SEARCH_DELAY).await;
                update(&this, cx, Workbench::palette_search);
            })
        });
        cx.notify();
    }

    fn palette_files(&mut self, query: &str, cx: &mut Context<Self>) {
        let (mode, rest) = Mode::of(query, self.state.read(cx), cx);
        let path = palette::place_in(rest).0.to_string();
        let Some(search) = self.state.read(cx).search() else {
            return;
        };
        search.names.clone().update(cx, |names, cx| match mode {
            Mode::Files if names.query() != Some(&path) => names.find(path, cx),
            Mode::Files => {}
            _ => names.stop(cx),
        });
    }

    fn palette_symbols(&mut self, query: &str, cx: &mut Context<Self>) {
        let (mode, rest) = Mode::of(query, self.state.read(cx), cx);
        let query = rest.trim().to_string();
        self.state.update(cx, |state, cx| match mode {
            Mode::Symbols => state.find_symbols(SymbolsOf::File, &query, cx),
            Mode::AllSymbols => state.find_symbols(SymbolsOf::Project, &query, cx),
            _ => state.stop_finding_symbols(cx),
        });
    }

    /// The threads of the other workspaces are read when the mode with them begins.
    fn palette_threads(&mut self, query: &str, cx: &mut Context<Self>) {
        let (mode, _) = Mode::of(query, self.state.read(cx), cx);
        let had_threads =
            std::mem::replace(&mut self.has_threads, mode == Mode::Threads);
        if self.has_threads && !had_threads {
            self.state
                .update(cx, window::WindowState::load_threads_elsewhere);
        }
    }

    fn palette_search(&mut self, cx: &mut Context<Self>) {
        self.palette_search = None;
        let Some(palette) = &self.palette else {
            return;
        };
        let query = palette.read(cx).query(cx);
        let (mode, rest) = Mode::of(&query, self.state.read(cx), cx);
        let text = rest.trim().to_string();
        // An empty query would erase the results in the panel Search, so it is left alone.
        if mode == Mode::Text
            && !text.is_empty()
            && let Some(search) = self.state.read(cx).search()
        {
            let contents = search.contents.clone();
            contents.update(cx, |it, cx| it.search_plain(text, cx));
        }
    }

    /// Scrolls the bar of tabs so that the open thread is seen. Only when another one was opened or
    /// a tab was added, or the bar would run away under the user's hand.
    fn reveal_thread_tab(&mut self, cx: &App) {
        let state = self.state.read(cx);
        let tabs = state.thread_tabs(cx);
        let shown = state.shown_thread().cloned();
        let now = (shown, tabs.len());
        if now == self.revealed {
            return;
        }
        let index = tabs.iter().position(|it| Some(&it.id) == now.0.as_ref());
        if let Some(index) = index {
            self.thread_scroll.scroll_to_item(index);
        }
        self.revealed = now;
    }

    fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.state
            .update(cx, |state, cx| state.open_panel(panel, cx));
    }

    /// Handles an action of the window. One that is not offered is not handled, so its key does
    /// nothing.
    fn on<A: Action + Default>(
        &self,
        root: Div,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> Div {
        if is_offered(&A::default(), self.state.read(cx), cx) {
            root.on_action(
                cx.listener(move |this, _: &A, window, cx| run(this, window, cx)),
            )
        } else {
            root
        }
    }

    /// Joins the actions of the window to the state. Each action is handled in one place.
    #[expect(
        clippy::too_many_lines,
        reason = "one line for each command, and all it does is to name its call"
    )]
    fn with_actions(&self, root: Div, cx: &Context<Self>) -> Div {
        // An action that only calls a method of the state.
        macro_rules! state_action {
            ($root:expr, $action:ty, $method:ident) => {
                self.on::<$action>(
                    $root,
                    |this, _, cx| {
                        this.state.update(cx, |state, cx| state.$method(cx));
                    },
                    cx,
                )
            };
        }
        macro_rules! panel_action {
            ($root:expr, $action:ty, $panel:expr) => {
                self.on::<$action>(
                    $root,
                    |this, _, cx| this.open_panel($panel, cx),
                    cx,
                )
            };
        }
        macro_rules! palette_action {
            ($root:expr, $action:ty, $mode:expr) => {
                self.on::<$action>(
                    $root,
                    |this, window, cx| {
                        this.open_palette($mode.prefix(), window, cx);
                    },
                    cx,
                )
            };
        }
        let root = state_action!(root, GoBack, go_back);
        let root = state_action!(root, GoForward, go_forward);
        let root = state_action!(root, ToggleSidebar, toggle_sidebar);
        let root = state_action!(root, ToggleThreadPanel, toggle_thread_panel);
        let root = state_action!(root, NewThread, create_thread);
        let root = state_action!(root, ShowOverview, go_home);
        let root = state_action!(root, ShowProblems, open_problems);
        let root = state_action!(root, AddWorkspace, choose_workspace);
        let root = state_action!(root, Save, save_file);
        let root = state_action!(root, SaveAll, save_all_files);
        let root = panel_action!(root, ShowExplorer, Panel::FileExplorer);
        let root = panel_action!(root, ShowChanges, Panel::Changes);
        let root = panel_action!(root, ShowPages, Panel::Pages);
        let root = panel_action!(root, ShowWorkflows, Panel::Workflows);
        let root = palette_action!(root, OpenCommands, Mode::Commands);
        let root = palette_action!(root, OpenThreads, Mode::Threads);
        let root = palette_action!(root, OpenPlaces, Mode::Places);
        let root = palette_action!(root, GoToLine, Mode::Line);
        let root = palette_action!(root, GoToSymbol, Mode::Symbols);
        let root = palette_action!(root, GoToProjectSymbol, Mode::AllSymbols);
        let root = state_action!(root, RestartServers, restart_servers);
        let root = state_action!(root, ToggleFormatOnSave, toggle_format_on_save);
        let root = self.with_editor_actions(root, cx);
        let root = self.with_change_actions(root, cx);
        let root = self.with_setup_actions(root, cx);
        let root = palette_action!(root, OpenThemes, Mode::Themes);
        let root = palette_action!(root, OpenTasks, Mode::Tasks);
        let root = palette_action!(root, OpenHelp, Mode::Help);

        let root = self.on::<OpenPalette>(
            root,
            |this, window, cx| {
                let mode = Mode::first(this.state.read(cx), cx);
                this.open_palette(mode.prefix(), window, cx);
            },
            cx,
        );
        let root = self.on::<ShowSearch>(
            root,
            |this, window, cx| {
                let selected = this.selected_words(window, cx);
                this.open_panel(Panel::Search, cx);
                let sidebar = this.sidebar.clone();
                sidebar.update(cx, |sidebar, cx| {
                    if let Some(text) = selected {
                        sidebar.search_for(text, window, cx);
                    }
                    sidebar.focus_search(window, cx);
                });
            },
            cx,
        );
        let root = self.on::<ToggleBottom>(
            root,
            |this, window, cx| {
                this.state.update(cx, window::WindowState::toggle_bottom);
                if this.state.read(cx).is_bottom_open {
                    let terminals = this.terminals.clone();
                    terminals.update(cx, |it, cx| it.focus(window, cx));
                }
            },
            cx,
        );
        let root = self.with_terminal_actions(root, cx);
        let root = self.on::<NewProject>(
            root,
            |this, window, cx| {
                project_view::new_project(this.state.clone(), window, cx);
            },
            cx,
        );
        let root = self.on::<RenameWorkspace>(
            root,
            |this, window, cx| {
                sidebar::rename_workspace(this.state.clone(), window, cx);
            },
            cx,
        );
        let root = self.on::<RemoveWorkspace>(
            root,
            |this, _, cx| {
                this.with_workspace(WindowState::remove_workspace, cx);
            },
            cx,
        );
        let root = self.on::<MoveWorkspaceUp>(
            root,
            |this, _, cx| {
                this.with_workspace(
                    |state, id, cx| state.move_workspace(id, true, cx),
                    cx,
                );
            },
            cx,
        );
        let root = self.on::<MoveWorkspaceDown>(
            root,
            |this, _, cx| {
                this.with_workspace(
                    |state, id, cx| state.move_workspace(id, false, cx),
                    cx,
                );
            },
            cx,
        );
        self.on::<CloseTab>(
            root,
            |this, _, cx| {
                this.state.update(cx, |state, cx| {
                    if let Some(index) = state.tab {
                        state.close_tab(index, cx);
                    }
                });
            },
            cx,
        )
    }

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

    fn with_terminal_actions(&self, root: Div, cx: &Context<Self>) -> Div {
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

    /// What is selected in the editor, when it has the focus. Not more lines, a search goes by one.
    fn selected_words(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if !self.file.read(cx).has_focus(window, cx) {
            return None;
        }
        let file = self.state.read(cx).active_file(cx)?;
        let document = file.document.ready()?.clone();
        let editor = document.update(cx, |document, cx| {
            document.editor(window, cx, |editor| editor)
        });
        let text = editor.read(cx).selected_value().to_string();
        let is_line = !text.trim().is_empty() && !text.contains('\n');
        is_line.then_some(text)
    }

    /// Does something with the selected workspace.
    fn with_workspace(
        &self,
        act: impl FnOnce(&mut WindowState, WorkspaceId, &mut Context<WindowState>),
        cx: &mut Context<Self>,
    ) {
        self.state.update(cx, |state, cx| {
            if let Some(workspace) = state.workspace.clone() {
                act(state, workspace.id, cx);
            }
        });
    }

    /// Hands the size of the second panel of a group to the state, after the user has dragged the
    /// border between the two. A panel that is not seen has no size.
    fn keep_size(
        &self,
        put: fn(&mut PanelSizes, f32),
    ) -> impl Fn(&Entity<ResizableState>, &mut Window, &mut App) + 'static {
        let state = self.state.clone();
        move |group, _, cx| {
            let size = group.read(cx).sizes().get(1).copied();
            if let Some(size) = size.filter(|size| *size > px(0.)) {
                state.update(cx, |state, cx| {
                    let mut sizes = state.panel_sizes;
                    put(&mut sizes, size.into());
                    state.set_panel_sizes(sizes, cx);
                });
            }
        }
    }
}

/// Whether the panel with the terminals is drawn.
fn is_bottom_seen(state: &WindowState) -> bool {
    state.is_bottom_open && state.offers_terminals()
}

fn notification(notice: &Notice) -> Notification {
    let message = notice.message.clone();
    let notification = match notice.level {
        NoticeLevel::Success => Notification::success(message),
        NoticeLevel::Warning => Notification::warning(message),
        NoticeLevel::Error => Notification::error(message),
    };
    notification.title(notice.title.clone())
}

impl Render for Workbench {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // A closed tab or dialog took the focus with it.
        if window.focused(cx).is_none() {
            self.focus.focus(window, cx);
        }
        self.reveal_thread_tab(cx);
        let state = self.state.read(cx);
        let is_bottom_seen = is_bottom_seen(state);
        let is_thread_open = state.is_thread_open;
        let sizes = state.panel_sizes;
        let bottom_height = sizes.bottom_height.map_or(BOTTOM_HEIGHT, px);
        let thread_width = sizes.thread_width.map_or(THREAD_WIDTH, px);
        let file = self.file.read(cx).status(cx);
        let palette = self.palette.as_ref().map(|command| {
            let (closing, changing) = (cx.entity(), cx.entity());
            let close: palette::Close = Rc::new(move |window, cx| {
                closing.update(cx, |this, cx| this.close_palette(window, cx));
            });
            let changed: palette::Changed = Rc::new(move |query, _, cx| {
                changing.update(cx, |this, cx| this.palette_changed(query, cx));
            });
            let previewing = cx.entity();
            let previewed: palette::Previewed = Rc::new(move |row, cx| {
                previewing.update(cx, |this, cx| this.preview_theme(row, cx));
            });
            let query = command.read(cx).query(cx);
            let focus = self.focus_before.clone();
            Palette::new(state, &query, focus, cx).render(
                command,
                &self.state,
                close,
                changed,
                previewed,
                cx,
            )
        });

        // The center and the terminal below it, on the right over the whole height the thread. The
        // borders can be dragged.
        let center = v_resizable("center")
            .on_resize(
                self.keep_size(|sizes, size| sizes.bottom_height = Some(size)),
            )
            .child(resizable_panel().child(self.center(window, cx)))
            .child(
                resizable_panel()
                    .visible(is_bottom_seen)
                    .size(bottom_height)
                    .child(
                        div()
                            .size_full()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(self.terminals.clone()),
                    ),
            );
        let content = h_resizable("content")
            .on_resize(self.keep_size(|sizes, size| sizes.thread_width = Some(size)))
            .child(resizable_panel().child(center))
            .child(
                resizable_panel()
                    .visible(is_thread_open)
                    .size(thread_width)
                    .size_range(THREAD_WIDTHS)
                    .child(self.thread_panel(window, cx)),
            );

        let root = v_flex()
            .relative()
            .size_full()
            // An empty element holds the focus of the window. On the root each click would take it
            // from the field the user types into.
            .child(div().absolute().size_0().track_focus(&self.focus))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground);
        self.with_actions(root, cx)
            .child(title_bar::title_bar(&self.state, window, cx))
            .child(
                h_flex()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.sidebar(window))
                    .child(div().h_full().flex_1().min_w_0().child(content)),
            )
            .child(self.status_bar(file, cx))
            .children(palette)
    }
}
