//! The palette. The first character of the query selects the mode: none finds a file, `>` a
//! command, `@` a thread, `:` a workspace or a project, `/` a task, `#` a text in files, `+` a line
//! of the open file, `=` a symbol of it, `%` a symbol of the whole project, `*` a theme, and `?` lists
//! the modes.
//!
//! `Command` of the library draws the field and the list. It can filter only by the whole query
//! with its prefix, so the filter is here and the library gets a finished list.

use loadable::Loadable;
use lsp::SymbolsOf;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::actions::Cancel;
use gpui_kit::component::{
    ActiveTheme, Icon, Sizable,
    command::{Command, CommandGroup, CommandItem, CommandState},
    h_flex, v_flex,
};
use gpui_kit::{
    Action, App, Context, Entity, FocusHandle, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Rems, SharedString, Styled, TestSupportExt, Window,
    deferred, div, px, rems,
};
use search::State;
use window::{EditorTab, TabKind, WindowState};

use crate::actions::{self, OpenPalette, is_offered};
use crate::changes::path_of;
use crate::editor::{GoToLine, GoToProjectSymbol, GoToSymbol};
use crate::keymap;

const WIDTH: Rems = rems(35.);

/// How many items of one group are shown. The archive and the files can have thousands of them.
const SHOWN: usize = 100;

/// A longer line of a match is cut.
const MAX_LINE: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Files,
    Commands,
    Threads,
    Places,
    Tasks,
    Text,
    /// A line of the open file, and a column after a colon.
    Line,
    /// Of the open file.
    Symbols,
    /// Of the whole project.
    AllSymbols,
    /// The one that is gone through is seen on the window at once.
    Themes,
    Help,
}

impl Mode {
    const PREFIXED: [(Mode, &str); 10] = [
        (Mode::Commands, ">"),
        (Mode::Threads, "@"),
        (Mode::Places, ":"),
        (Mode::Tasks, "/"),
        (Mode::Text, "#"),
        (Mode::Line, "+"),
        (Mode::Symbols, "="),
        (Mode::AllSymbols, "%"),
        (Mode::Themes, "*"),
        (Mode::Help, "?"),
    ];

    /// The mode by the first character and the rest of the query after the prefix.
    fn parse(query: &str) -> (Mode, &str) {
        let mut known = Self::PREFIXED.iter();
        let found = known
            .find_map(|(mode, prefix)| Some((*mode, query.strip_prefix(prefix)?)));
        found.unwrap_or((Mode::Files, query))
    }

    /// The mode of the query. In place of one that is not offered there are the modes that are.
    pub fn of<'a>(query: &'a str, state: &WindowState, cx: &App) -> (Mode, &'a str) {
        let (mode, rest) = Self::parse(query);
        if mode.is_offered(state, cx) {
            (mode, rest)
        } else {
            (Mode::Help, "")
        }
    }

    /// The mode the palette opens in when the user has not chosen one.
    pub fn first(state: &WindowState, cx: &App) -> Mode {
        if Mode::Files.is_offered(state, cx) {
            Mode::Files
        } else {
            Mode::Commands
        }
    }

    fn is_offered(self, state: &WindowState, cx: &App) -> bool {
        match self {
            Mode::Files | Mode::Text => state.offers_search(),
            Mode::Threads => state.offers_threads(),
            Mode::Tasks => state.offers_tasks(),
            Mode::Themes => state.offers_settings(cx),
            Mode::Line => is_offered(&GoToLine, state, cx),
            Mode::Symbols => is_offered(&GoToSymbol, state, cx),
            Mode::AllSymbols => is_offered(&GoToProjectSymbol, state, cx),
            Mode::Commands | Mode::Places | Mode::Help => true,
        }
    }

    /// What it is in one word for the empty field, and in a sentence for `?`.
    fn describe(self, state: &WindowState) -> (&'static str, &'static str) {
        match self {
            Mode::Files => ("Go to file", "Go to a file, just type its name"),
            Mode::Commands => ("commands", "Run a command"),
            Mode::Threads => ("threads", "Go to a thread, the archived ones too"),
            Mode::Places if state.workspace.is_some() => {
                ("projects", "Go to a project or another workspace")
            }
            Mode::Places => ("workspaces", "Go to another workspace"),
            Mode::Tasks => ("tasks", "Run a task of the Taskfile"),
            Mode::Text => ("text", "Search the text of the files"),
            Mode::Line => ("line", "Go to a line of the open file"),
            Mode::Symbols => ("symbols", "Go to a symbol of the open file"),
            Mode::AllSymbols => {
                ("project symbols", "Go to a symbol of the whole project")
            }
            Mode::Themes => ("themes", "Change the theme"),
            Mode::Help => ("help", "Show these modes"),
        }
    }

    /// The offered modes, the one without a prefix is the first.
    fn offered(
        state: &WindowState,
        cx: &App,
    ) -> impl Iterator<Item = (Mode, &'static str)> {
        std::iter::once((Mode::Files, ""))
            .chain(Self::PREFIXED)
            .filter(|(mode, _)| mode.is_offered(state, cx))
    }

    /// The text of the empty field.
    fn placeholder(state: &WindowState, cx: &App) -> String {
        let modes = Self::offered(state, cx).map(|(mode, prefix)| {
            let (name, _) = mode.describe(state);
            format!("{prefix} {name}").trim_start().to_string()
        });
        modes.collect::<Vec<_>>().join(",  ")
    }

    pub fn prefix(self) -> &'static str {
        let mut known = Self::PREFIXED.iter();
        known
            .find(|(mode, _)| *mode == self)
            .map_or("", |(_, prefix)| prefix)
    }
}

/// Closes the palette.
pub type Close = Rc<dyn Fn(&mut Window, &mut App)>;

/// The query has changed.
pub type Changed = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// What an item does with the state.
type Change = dyn Fn(&mut WindowState, &mut Context<WindowState>);

/// What happens when an item is confirmed.
enum Run {
    /// A command of the window, `Workbench` handles it.
    Action(Box<dyn Action>),
    State(Rc<Change>),
    /// Writes the prefix of a mode into the field and leaves the palette open.
    Prefix(&'static str),
    Theme(ThemeRow),
}

/// A theme by its name.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ThemeRow {
    pub name: SharedString,
    pub is_dark: bool,
}

/// The user goes through the themes and is at this one.
pub(crate) type Previewed = Rc<dyn Fn(&ThemeRow, &mut App)>;

type Item = (CommandItem, Run);

/// The groups for one query, and for each item what it does.
pub(crate) struct Palette {
    groups: Vec<CommandGroup>,
    runs: Vec<Vec<Run>>,
    /// What is shown in place of an empty list.
    empty: &'static str,
    placeholder: String,
    /// Where the user was, the keys of the commands are those that hold there.
    focus: Option<FocusHandle>,
}

impl Palette {
    pub fn new(
        state: &WindowState,
        query: &str,
        focus: Option<FocusHandle>,
        cx: &App,
    ) -> Self {
        let mut palette = Self {
            groups: Vec::new(),
            runs: Vec::new(),
            empty: "Nothing matches",
            placeholder: Mode::placeholder(state, cx),
            focus,
        };
        let (mode, rest) = Mode::of(query, state, cx);
        let words = Words::new(rest);
        match mode {
            Mode::Files => palette.files(state, rest, cx),
            Mode::Commands => palette.commands(state, &words, cx),
            Mode::Threads => palette.threads(state, &words, cx),
            Mode::Places => palette.places(state, &words, cx),
            Mode::Tasks => palette.tasks(state, &words, cx),
            Mode::Text => palette.text(state, rest.trim(), cx),
            Mode::Line => palette.line(state, rest.trim(), cx),
            Mode::Symbols | Mode::AllSymbols => {
                palette.symbols(state, rest.trim(), cx);
            }
            Mode::Themes => palette.themes(state, &words, cx),
            Mode::Help => palette.help(state, cx),
        }
        palette
    }

    fn group(
        &mut self,
        label: impl Into<SharedString>,
        items: impl IntoIterator<Item = Item>,
    ) {
        let (items, runs): (Vec<_>, Vec<_>) = items.into_iter().take(SHOWN).unzip();
        if items.is_empty() {
            return;
        }
        self.groups
            .push(CommandGroup::new().label(label).items(items));
        self.runs.push(runs);
    }

    /// Without a query the open tabs and the files that were open, the last seen first. With one the
    /// files of the folder that is worked over, `main.rs:12:5` goes to a place in them.
    fn files(&mut self, state: &WindowState, query: &str, cx: &App) {
        let (path, place) = place_in(query);
        if path.is_empty() {
            return self.recent(state, cx);
        }
        let Some(search) = state.search() else {
            return;
        };
        let found = search.names.read(cx).found();
        self.empty = match found {
            loadable::Loadable::Loading => "Searching…",
            loadable::Loadable::Failed(_) => "The files cannot be searched",
            loadable::Loadable::Ready(_) => "No file matches",
        };
        let files = found.items().iter().map(|path| {
            let clicked = path.clone();
            let label = match place {
                Some((line, _)) => format!("{path}:{line}"),
                None => path.clone(),
            };
            item(
                label,
                ui::file_icon(path, cx),
                move |state, cx| match place {
                    Some(place) => state.open_match(clicked.clone(), place, 0, cx),
                    None => state.open_file(clicked.clone(), cx),
                },
            )
        });
        self.group("Files", files);
    }

    fn recent(&mut self, state: &WindowState, cx: &App) {
        self.empty = "Type a part of the path of a file";
        let recent = &state.recent_tabs;
        let mut open: Vec<_> = state.tabs.iter().enumerate().collect();
        // The one in sight is the last: who opens the palette goes elsewhere.
        open.sort_by_key(|(ix, tab)| {
            let seen = recent.iter().position(|it| it == *tab);
            (state.tab == Some(*ix), seen.unwrap_or(usize::MAX))
        });
        let open = open.into_iter().map(|(ix, tab)| {
            let (icon, label) = match tab.kind {
                TabKind::File => (ui::file_icon(&tab.path, cx), tab.path.clone()),
                TabKind::Diff => (
                    Icon::new(IconName::FileDiff),
                    format!("{}  ·  diff", path_of(tab)),
                ),
                TabKind::Edit(_) => (
                    Icon::new(IconName::FilePen),
                    format!("{}  ·  by Claude", tab.path),
                ),
                TabKind::Workflow(_) => {
                    let name = state.tab_name(tab, cx);
                    (
                        Icon::new(IconName::Workflow),
                        format!("{name}  ·  workflow"),
                    )
                }
            };
            item(label, icon, move |state, cx| {
                state.select_tab(ix, cx);
            })
        });
        self.group("Open tabs", open);

        let cwd = state.cwd();
        let is_closed = |tab: &&EditorTab| {
            tab.kind == TabKind::File
                && Some(&tab.cwd) == cwd.as_ref()
                && !state.tabs.contains(tab)
        };
        let closed = recent.iter().filter(is_closed).map(|tab| {
            let path = tab.path.clone();
            item(path.clone(), ui::file_icon(&path, cx), move |state, cx| {
                state.open_file(path.clone(), cx);
            })
        });
        self.group("Recent files", closed);
    }

    /// The theme that is highlighted after another word was written. The list tells only of a step in it.
    pub(crate) fn first_theme(&self) -> Option<&ThemeRow> {
        match self.runs.first()?.first()? {
            Run::Theme(row) => Some(row),
            _ => None,
        }
    }

    fn commands(&mut self, state: &WindowState, words: &Words, cx: &App) {
        let focus = self.focus.clone();
        let commands = actions::commands()
            .into_iter()
            .filter(|(label, ..)| words.are_in(label))
            .filter(|(.., action)| {
                if action.partial_eq(&OpenPalette) {
                    // Its key opens the palette all the same, only in another mode.
                    Mode::Files.is_offered(state, cx)
                } else {
                    is_offered(action.as_ref(), state, cx)
                }
            })
            .map(|(label, icon, action)| {
                command(label, icon, action, focus.clone())
            });
        self.group("Commands", commands);
        self.empty = "No command matches";
    }

    /// Those of the workspace, first the open ones, then the archived ones, and after them those of the
    /// other workspaces. In each group the last used is the first.
    fn threads(&mut self, state: &WindowState, words: &Words, cx: &App) {
        self.empty = match state.thread_list(cx) {
            None | Some(Loadable::Loading) => "Loading…",
            Some(Loadable::Failed(_)) => "The threads cannot be loaded",
            Some(Loadable::Ready(_)) => "No thread matches",
        };
        for (label, is_archived) in [("Threads", false), ("Archived", true)] {
            let threads = state.all_threads(cx).iter();
            let mut threads: Vec<_> =
                threads.filter(|it| it.archived == is_archived).collect();
            threads.sort_by_key(|it| std::cmp::Reverse(it.modified));
            let threads = threads.into_iter().filter_map(|thread| {
                let project = state.project_of(thread, cx);
                let label = match project {
                    Some(project) => {
                        format!("{}  ·  {}", thread.title, project.name)
                    }
                    None => thread.title.clone(),
                };
                let id = thread.id.clone();
                words.are_in(&label).then(|| {
                    item(
                        label,
                        thread_view::thread_icon(thread.status, cx),
                        move |state, cx| {
                            state.open_thread(id.clone(), cx);
                        },
                    )
                })
            });
            self.group(label, threads.collect::<Vec<_>>());
        }
        let elsewhere = state.threads().map(|it| it.read(cx).elsewhere());
        for (workspace, threads) in elsewhere.unwrap_or_default() {
            let threads = threads.iter().filter(|it| words.are_in(&it.title));
            let threads = threads.map(|thread| {
                let label = if thread.archived {
                    format!("{}  ·  archived", thread.title)
                } else {
                    thread.title.clone()
                };
                let (workspace, id) = (workspace.clone(), thread.id.clone());
                let icon = thread_view::thread_icon(thread.status, cx);
                item(label, icon, move |state, cx| {
                    state.open_thread_in(workspace.clone(), id.clone(), cx);
                })
            });
            let label = format!("Threads in {}", workspace.name);
            self.group(label, threads.collect::<Vec<_>>());
        }
    }

    fn places(&mut self, state: &WindowState, words: &Words, cx: &App) {
        let projects = state.projects(cx).items().iter().filter(|it| !it.archived);
        let projects = projects.filter(|it| words.are_in(&it.name)).map(|project| {
            let id = project.id.clone();
            item(
                project.name.clone(),
                Icon::new(IconName::Layers),
                move |state, cx| state.open_project(id.clone(), cx),
            )
        });
        self.group("Projects", projects.collect::<Vec<_>>());

        let selected = state.workspace.as_ref().map(|it| &it.id);
        let workspaces = state.workspaces(cx).items().iter();
        let workspaces = workspaces
            .filter(|it| Some(&it.id) != selected)
            .filter_map(|workspace| {
                let label = format!("{}  ·  {}", workspace.name, workspace.label);
                let clicked = workspace.clone();
                words.are_in(&label).then(|| {
                    item(label, Icon::new(IconName::FolderGit2), move |state, cx| {
                        state.select_workspace(clicked.clone(), cx);
                    })
                })
            });
        self.group("Workspaces", workspaces.collect::<Vec<_>>());
        self.empty = if state.workspace.is_some() {
            "No project or other workspace matches"
        } else {
            "No other workspace matches"
        };
    }

    /// The tasks of the Taskfile of the folder that is worked over. The selected one runs in a new
    /// terminal.
    fn tasks(&mut self, state: &WindowState, words: &Words, cx: &App) {
        let tasks = state.tasks(cx).iter().filter_map(|task| {
            let label = format!("{}  ·  {}", task.name, task.description);
            let name = task.name.clone();
            words.are_in(&label).then(|| {
                item(label, Icon::new(IconName::Play), move |state, cx| {
                    state.run_task(name.clone(), cx);
                })
            })
        });
        self.group("Tasks", tasks.collect::<Vec<_>>());
        self.empty = "No task of the Taskfile matches";
    }

    /// The matches of the same search the panel Search has. A group is a file, an item is a line.
    fn text(&mut self, state: &WindowState, query: &str, cx: &App) {
        if query.is_empty() {
            self.empty = "Type the text to search for";
            return;
        }
        let Some(search) = state.search() else {
            return;
        };
        let search = search.contents.read(cx);
        // The search is delayed, until then the state has the results of an older query.
        if search.query().text != query || search.is_old() {
            self.empty = "Searching…";
            return;
        }
        self.empty = match search.state() {
            State::Idle | State::Running | State::Stopped => "Searching…",
            State::BadPattern(_) => "This is no regular expression",
            State::Failed(_) => "The files cannot be searched",
            State::Done { .. } => "The text is in no file",
        };
        let mut left = SHOWN;
        for file in search.files() {
            if left == 0 {
                break;
            }
            let lines = file.lines.iter().take(left).map(|line| {
                let text: String = line.text.trim().chars().take(MAX_LINE).collect();
                let (path, number) = (file.path.clone(), line.line);
                let (column, length) = line.first();
                item(
                    format!("{number}:  {text}"),
                    Icon::new(IconName::TextSearch),
                    move |state, cx| {
                        let place = (number, column);
                        state.open_match(path.clone(), place, length, cx);
                    },
                )
            });
            let lines: Vec<_> = lines.collect();
            left -= lines.len();
            self.group(file.path.clone(), lines);
        }
    }

    /// The line that the query names, `120` or `120:8`.
    fn line(&mut self, state: &WindowState, query: &str, cx: &App) {
        let file = state.active_file(cx).and_then(|it| it.document.ready());
        let lines = file.map_or(0, |it| it.read(cx).lines());
        let (line, column) = query.split_once(':').unwrap_or((query, "1"));
        // While the column is being written, it is the first one.
        let column = column.trim().parse().unwrap_or(1);
        self.empty = match line.trim().parse::<usize>() {
            Ok(line) if (1..=lines).contains(&line) => {
                let go = item(
                    format!("Go to line {line} of {lines}"),
                    Icon::new(IconName::ArrowRight),
                    move |state, cx| state.go_to_line(line, column, cx),
                );
                return self.group("Line", [go]);
            }
            Ok(_) => "The file has no such line",
            Err(_) => "Type the number of a line, such as 120 or 120:8",
        };
    }

    /// Those of the file, or of the whole project when the state searches there.
    fn symbols(&mut self, state: &WindowState, query: &str, cx: &App) {
        let symbols = state.symbols().read(cx);
        let of = symbols.of();
        self.empty = match symbols.found() {
            _ if of == Some(SymbolsOf::Project) && query.is_empty() => {
                "Type a part of the name of a symbol"
            }
            Loadable::Loading => "Asking the language server…",
            Loadable::Failed(_) => "The language server has not answered",
            Loadable::Ready(_) => "No symbol matches",
        };
        let symbols = symbols.found().items().iter().map(|symbol| {
            // In the order of the text, what is inside of another one is moved to the right.
            let indent = "    ".repeat(symbol.depth);
            let mut label = format!("{indent}{}  ·  {}", symbol.name, symbol.kind);
            for more in [&symbol.container, &symbol.path].into_iter().flatten() {
                // The indent says it already.
                if symbol.depth == 0 {
                    label.push_str("  ·  ");
                    label.push_str(more);
                }
            }
            let clicked = symbol.clone();
            item(label, Icon::new(IconName::ArrowRight), move |state, cx| {
                state.go_to_symbol(&clicked, cx);
            })
        });
        self.group("Symbols", symbols.collect::<Vec<_>>());
    }

    /// The one that is on is the first, so that nothing changes before the user goes on.
    fn themes(&mut self, state: &WindowState, words: &Words, cx: &App) {
        self.empty = "No theme matches";
        let on = [true, false].map(|is_dark| {
            let window = &state.settings(cx).window;
            if is_dark {
                window.dark_theme.clone()
            } else {
                window.light_theme.clone()
            }
        });
        let is_dark_now = ui::is_dark(state.settings(cx), cx);
        for is_dark in [is_dark_now, !is_dark_now] {
            let on = on[usize::from(!is_dark)].as_str();
            let mut names = ui::theme_names(is_dark, cx);
            names.sort_by_key(|name| name.as_ref() != on);
            let names = names.into_iter().filter(|name| words.are_in(name));
            let rows = names.map(|name| {
                let icon = if is_dark {
                    IconName::Moon
                } else {
                    IconName::Sun
                };
                let item = CommandItem::new()
                    .label(name.clone())
                    .icon(Icon::new(icon))
                    .checked(is_dark == is_dark_now && name.as_ref() == on);
                (item, Run::Theme(ThemeRow { name, is_dark }))
            });
            let label = if is_dark { "Dark" } else { "Light" };
            self.group(label, rows.collect::<Vec<_>>());
        }
    }

    fn help(&mut self, state: &WindowState, cx: &App) {
        let modes = Mode::offered(state, cx).filter(|(mode, _)| *mode != Mode::Help);
        let modes = modes.map(|(mode, prefix)| {
            let (_, hint) = mode.describe(state);
            let label = match prefix {
                "" => hint.to_string(),
                prefix => format!("{prefix}   {hint}"),
            };
            let item = CommandItem::new()
                .label(label)
                .icon(Icon::new(IconName::Search));
            (item, Run::Prefix(prefix))
        });
        self.group("Modes", modes.collect::<Vec<_>>());
    }

    /// The palette over the whole window: a click beside it closes it.
    pub fn render(
        self,
        command: &Entity<CommandState>,
        state: &Entity<WindowState>,
        close: Close,
        changed: Changed,
        previewed: Previewed,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (state, runs, empty) = (state.clone(), Rc::new(self.runs), self.empty);
        let selectable = runs.clone();
        let (confirmed, cancelled, clicked_out) =
            (close.clone(), close.clone(), close);
        let (prefixed, escaped) = (command.clone(), command.clone());
        let escaped_state = state.clone();
        let list = Command::new(command)
            .placeholder(self.placeholder)
            // The filter has run here, the library would search for the prefix of the mode too.
            .filterable(false)
            .max_h(px(420.))
            .large()
            .empty(move |_, _, cx| {
                div()
                    .w_full()
                    .py_6()
                    .text_center()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(empty)
            })
            .on_query(move |query, window, cx| changed(query, window, cx))
            .on_select(move |index, _, cx| {
                let group = selectable.get(index.section);
                if let Some(Run::Theme(row)) = group.and_then(|it| it.get(index.row))
                {
                    previewed(row, cx);
                }
            })
            .on_confirm(move |index, window, cx| {
                let Some(run) =
                    runs.get(index.section).and_then(|it| it.get(index.row))
                else {
                    return;
                };
                if let Run::Prefix(prefix) = run {
                    prefixed.update(cx, |command, cx| {
                        command.set_query(*prefix, window, cx);
                    });
                    return;
                }
                // The palette is closed and the focus goes back to the window first, only then
                // something happens. So an action is run from where the keys of the window hold,
                // and the closing does not take away a focus the action takes for itself (a
                // terminal, a form).
                confirmed(window, cx);
                match run {
                    Run::Action(action) => {
                        window.dispatch_action(action.boxed_clone(), cx);
                    }
                    Run::State(run) => state.update(cx, |state, cx| run(state, cx)),
                    Run::Theme(row) => state.update(cx, |state, cx| {
                        let is_dark_now = ui::is_dark(state.settings(cx), cx);
                        let preferences = state.preferences().clone();
                        let (name, is_dark) = (row.name.as_ref(), row.is_dark);
                        preferences.update(cx, |it, cx| {
                            it.choose_theme(name, is_dark, is_dark_now, cx);
                        });
                    }),
                    Run::Prefix(_) => {}
                }
            });
        let list = self.groups.into_iter().fold(list, Command::group);

        deferred(
            div()
                .id("palette")
                .test_support()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                // Escape first erases the text after the prefix and the second time closes the
                // palette. The library would erase the prefix too and close it the third time.
                .capture_action(move |_: &Cancel, window, cx| {
                    cx.stop_propagation();
                    let query = escaped.read(cx).query(cx);
                    let (mode, rest) = Mode::of(&query, escaped_state.read(cx), cx);
                    if rest.is_empty() {
                        cancelled(window, cx);
                    } else {
                        escaped.update(cx, |command, cx| {
                            command.set_query(mode.prefix(), window, cx);
                        });
                    }
                })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    clicked_out(window, cx);
                })
                .child(
                    v_flex().w_full().items_center().pt_1().child(
                        div()
                            .w(WIDTH)
                            .max_w_full()
                            .rounded(theme.radius_lg)
                            .bg(theme.popover)
                            .shadow_lg()
                            // A click into the palette must not close it.
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .child(list),
                    ),
                ),
        )
        .with_priority(1)
    }
}

/// The path in a query for files, and the line and the column after it, as in `main.rs:12:5`. What
/// follows them, as in a message of a compiler, is left out.
pub(crate) fn place_in(query: &str) -> (&str, Option<(usize, usize)>) {
    let query = query.trim();
    let mut parts = query.split(':');
    let path = parts.next().unwrap_or_default();
    let number = |part: Option<&str>| part?.trim().parse::<usize>().ok();
    match (parts.next(), number(query.split(':').nth(1))) {
        // The number is still to be written.
        (Some(""), _) => (path, None),
        (_, Some(line)) => (path, Some((line, number(parts.next()).unwrap_or(1)))),
        // Not a place, a name can have a colon too.
        (_, None) => (query, None),
    }
}

/// The words of the query in lower case. An item fits when it has all of them, in any order.
struct Words(Vec<String>);

impl Words {
    fn new(query: &str) -> Self {
        let words = query.split_whitespace().map(str::to_lowercase);
        Self(words.collect())
    }

    fn are_in(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        self.0.iter().all(|word| text.contains(word))
    }
}

fn item(
    label: String,
    icon: Icon,
    run: impl Fn(&mut WindowState, &mut Context<WindowState>) + 'static,
) -> Item {
    let text = SharedString::from(label);
    // Drawn here, the library would cut a long one without a mark.
    let item = CommandItem::new().label(text.clone()).child(move |_, _| {
        h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(icon.clone().size_4())
            .child(div().flex_1().min_w_0().truncate().child(text.clone()))
    });
    (item, Run::State(Rc::new(run)))
}

/// The row of a command with its key. It is drawn here: for an item with an action the library
/// would run the action itself, before the palette is closed.
fn command(
    label: &'static str,
    icon: IconName,
    action: Box<dyn Action>,
    focus: Option<FocusHandle>,
) -> Item {
    let shown = action.boxed_clone();
    let item = CommandItem::new().label(label).child(move |window, _| {
        h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(Icon::new(icon).size_4())
            .child(div().flex_1().min_w_0().truncate().child(label))
            .children(keymap::key_of(shown.as_ref(), focus.as_ref(), window))
    });
    (item, Run::Action(action))
}

#[cfg(test)]
mod tests {
    // `use super::*` would bring the `test` of GPUI too, which would win over the usual one.
    use super::{Mode, Words, place_in};

    #[test]
    fn a_place_in_a_file_is_after_its_path() {
        for (query, path, place) in [
            (" src/main.rs ", "src/main.rs", None),
            ("main.rs:", "main.rs", None),
            ("main.rs:12", "main.rs", Some((12, 1))),
            ("main.rs:12:", "main.rs", Some((12, 1))),
            ("main.rs:12:5", "main.rs", Some((12, 5))),
            ("main.rs:12:5: error", "main.rs", Some((12, 5))),
            ("a:b.txt", "a:b.txt", None),
            ("", "", None),
        ] {
            assert_eq!(place_in(query), (path, place), "{query:?}");
        }
    }

    #[test]
    fn first_character_chooses_the_mode() {
        assert_eq!(Mode::parse(""), (Mode::Files, ""));
        assert_eq!(Mode::parse("main.rs"), (Mode::Files, "main.rs"));
        assert_eq!(Mode::parse(">toggle"), (Mode::Commands, "toggle"));
        assert_eq!(Mode::parse("@"), (Mode::Threads, ""));
        assert_eq!(Mode::parse(": gpui"), (Mode::Places, " gpui"));
        assert_eq!(Mode::parse("/build"), (Mode::Tasks, "build"));
        assert_eq!(Mode::parse("#a > b"), (Mode::Text, "a > b"));
        assert_eq!(Mode::parse("+12:3"), (Mode::Line, "12:3"));
        assert_eq!(Mode::parse("=new"), (Mode::Symbols, "new"));
        assert_eq!(Mode::parse("%new"), (Mode::AllSymbols, "new"));
        assert_eq!(Mode::parse("*one"), (Mode::Themes, "one"));
        assert_eq!(Mode::parse("?"), (Mode::Help, ""));
        for (mode, prefix) in Mode::PREFIXED {
            assert_eq!(mode.prefix(), prefix);
        }
        assert_eq!(Mode::Files.prefix(), "");

        let words = Words::new("Side  TOGGLE");
        assert!(words.are_in("Toggle Sidebar") && !words.are_in("Toggle Terminal"));
        assert!(Words::new("").are_in("anything"));
    }
}
