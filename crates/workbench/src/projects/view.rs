//! The Projects section over the file explorer: the projects and under each the threads of its
//! agents.
//!
//! It is one list for the keyboard: the arrows go through the rows and the focus stays on it, see
//! [`Section::key`].

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use agent_ui::{ThreadInfo, ThreadState, thread_age};
use app_types::{
    focus::Focus,
    id::WindowTabId,
    panel::kind::PanelKind,
    workspace::{ShowThread, project_folder},
};
use chrono::Utc;
use command::{
    CommandExecuted, CommandKind, LapceCommand, LapceWorkbenchCommand, WindowCommand,
};
use common::CommonData;
use editor::{EditorData, editors::Editors, text_input::TextInputBuilder};
use floem::{
    AnyView, IntoView, ParentView, Timer, View, ViewId,
    accesskit::Role,
    event::{EventPropagation, listener},
    menu::Menu,
    reactive::{Effect, Memo, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith},
    style::CursorStyle,
    ui_events::keyboard::{Key, KeyboardEvent, Modifiers, NamedKey},
    views::{
        Decorators, Empty, Label, Scroll, Stack, Svg, editor::text::SystemClipboard,
    },
    window::Window,
};
use keypress::{KeyPressFocus, condition::Condition};
use language::{
    command::{EditCommand, FocusCommand, MoveCommand},
    mode::Mode,
    register::Clipboard,
};
use settings::{color::LapceColor, icon::LapceIcons};
use ui::{
    focus_target::navigable,
    keyed_stack::keyed_stack,
    spinner::spinner,
    widgets::{clickable_icon, tooltip_label},
};

use super::{
    ProjectsData,
    rows::{Known, MORE, Row, SHOWN, project_name, rows},
    state_color, state_name,
};
use crate::agent::{AgentData, set_text, text_of};

/// The projects as one window tab shows them.
#[derive(Clone)]
pub struct ProjectsPanel {
    /// What all window tabs share.
    pub data: ProjectsData,
    /// The view of the list, once there is one.
    list: RwSignal<Option<ViewId>>,
    /// The row the keys are for.
    selected: RwSignal<Option<Row>>,
}

impl ProjectsPanel {
    pub(crate) fn new(cx: Scope, data: ProjectsData) -> Self {
        Self {
            data,
            list: cx.create_rw_signal(None),
            selected: cx.create_rw_signal(None),
        }
    }

    /// Gives the keys to the list.
    pub(crate) fn focus(&self) {
        self.data.unfold_section();
        if let Some(list) = self.list.get_untracked() {
            list.request_focus();
        }
    }
}

/// The section and what its rows need.
#[derive(Clone)]
struct Section {
    panel: ProjectsPanel,
    data: ProjectsData,
    tab: WindowTabId,
    /// The project of the window tab.
    here: Option<PathBuf>,
    agent: AgentData,
    common: Rc<CommonData>,
    filter: EditorData,
    title: EditorData,
    /// The thread that is being given another title.
    renaming: RwSignal<Option<Row>>,
    /// How many threads are shown of the projects where the user asked for more.
    limits: RwSignal<HashMap<PathBuf, usize>>,
    /// The project that is being dragged.
    dragging: RwSignal<Option<PathBuf>>,
    /// Grows each minute the window tab is in front, for the ages of the threads.
    minutes: RwSignal<u32>,
    /// What had the keys before the list.
    focus_before: RwSignal<Focus>,
    in_front: RwSignal<bool>,
    rows: Memo<Vec<Row>>,
    views: Rc<RefCell<HashMap<Row, ViewId>>>,
}

/// The buttons beside the name of the section.
pub(crate) fn projects_header(
    panel: &ProjectsPanel,
    tab: WindowTabId,
    common: &Rc<CommonData>,
) -> impl View + use<> {
    let config = common.config;
    let workbench_command = common.workbench_command;
    let data = panel.data.clone();
    Stack::horizontal()
        .children((
            Label::new("Projects")
                .style(|s| s.selectable(false).flex_grow(1.0).min_width(0.0)),
            clickable_icon(
                || LapceIcons::REFRESH,
                move || data.refresh(tab),
                || false,
                || false,
                || "Refresh Projects",
                config,
            ),
            clickable_icon(
                || LapceIcons::ADD,
                move || workbench_command.send(LapceWorkbenchCommand::OpenFolder),
                || false,
                || false,
                || "Add Project",
                config,
            ),
        ))
        .style(|s| s.flex_grow(1.0).min_width(0.0))
}

/// The filter and the list. `is_shown` says whether the user can see the section. `height` is
/// told how high it needs to be to show everything.
pub(crate) fn projects_section<F: Fn() -> bool + 'static>(
    panel: &ProjectsPanel,
    tab: WindowTabId,
    agent: &AgentData,
    editors: Editors,
    in_front: RwSignal<bool>,
    is_shown: F,
    height: RwSignal<f64>,
) -> impl View + use<F> {
    let section = Section::new(panel, tab, agent, editors, in_front);
    let config = section.common.config;
    let list_height = RwSignal::new(0.0);
    let filter_height = RwSignal::new(0.0);
    Effect::new(move |_| height.set(list_height.get() + filter_height.get()));

    {
        let data = section.data.clone();
        let bridge = agent.bridge.clone();
        // They are listed also once the bridge is set up.
        let is_shown = Memo::new(move |_| is_shown() && bridge.is_set_up());
        Effect::new(move |_| {
            if is_shown.get() {
                Effect::untrack(|| data.list_threads(Some(tab), false));
            }
        });
    }
    let stop_counting = each_minute(section.in_front, section.minutes);

    let filter = TextInputBuilder::new()
        .key_focus(InputKeys {
            editor: section.filter.clone(),
            enter: {
                let section = section.clone();
                Rc::new(move || section.open_first())
            },
            escape: {
                let filter = section.filter.clone();
                Rc::new(move || set_text(&filter, ""))
            },
            down: {
                let section = section.clone();
                Rc::new(move || section.go_to_list())
            },
        })
        .build_editor(section.filter.clone())
        .placeholder(|| "Filter threads".to_string())
        .semantics(|node| node.set_label("Filter threads"))
        .style(move |s| {
            s.width_full()
                .border(1.0)
                .border_radius(6.0)
                .border_color(config.get().color(LapceColor::LAPCE_BORDER))
        });
    let filter = Stack::new()
        .children(filter)
        .on_event_stop(listener::LayoutChanged, move |_, e| {
            filter_height.set(e.new_box.height());
        })
        .style(|s| s.width_full().padding_horiz(10.0).padding_vert(4.0));

    let list = section
        .list()
        .on_event_stop(listener::LayoutChanged, move |_, e| {
            list_height.set(e.new_box.height());
        });
    let scroll = Scroll::new(list).accessible_label("Projects").style(|s| {
        s.width_full()
            .flex_grow(1.0)
            .flex_basis(0.0)
            .min_height(0.0)
            .overflow_x(floem::taffy::Overflow::Hidden)
    });
    Stack::vertical()
        .children((filter, scroll))
        .on_cleanup(stop_counting)
        .style(|s| {
            s.width_full()
                .flex_grow(1.0)
                .flex_basis(0.0)
                .min_height(0.0)
        })
}

/// Counts the minutes while `runs`, until what it returns is called.
fn each_minute(runs: RwSignal<bool>, minutes: RwSignal<u32>) -> impl Fn() + 'static {
    fn go_on(minutes: RwSignal<u32>, timer: Rc<RefCell<Option<Timer>>>) {
        let next = timer.clone();
        let after = Timer::after(Duration::from_secs(60), move || {
            minutes.update(|minutes| *minutes = minutes.wrapping_add(1));
            go_on(minutes, next);
        });
        timer.replace(Some(after));
    }
    let timer: Rc<RefCell<Option<Timer>>> = Rc::default();
    let stop = {
        let timer = timer.clone();
        move || {
            if let Some(timer) = timer.take() {
                timer.cancel();
            }
        }
    };
    let stop_before = stop.clone();
    Effect::new(move |_| {
        stop_before();
        if runs.get() {
            minutes.update(|minutes| *minutes = minutes.wrapping_add(1));
            go_on(minutes, timer.clone());
        }
    });
    stop
}

impl Section {
    fn new(
        panel: &ProjectsPanel,
        tab: WindowTabId,
        agent: &AgentData,
        editors: Editors,
        in_front: RwSignal<bool>,
    ) -> Self {
        let common = agent.common.clone();
        let cx = common.scope;
        let data = panel.data.clone();
        let filter = editors.make_local(cx, common.clone());
        let limits = RwSignal::new(HashMap::new());
        let rows = {
            let data = data.clone();
            let filter = filter.clone();
            Memo::new(move |_| {
                let known = |path: &Path| Known {
                    threads: data.threads.project(path),
                    infos: data.threads.infos(path),
                    is_missing: data.is_missing(path),
                };
                let filter = text_of(&filter);
                limits.with(|limits| rows(&data.list(), known, &filter, limits))
            })
        };
        Self {
            panel: panel.clone(),
            data,
            tab,
            here: common.workspace.path.as_deref().map(project_folder),
            agent: agent.clone(),
            filter,
            title: editors.make_local(cx, common.clone()),
            common,
            renaming: RwSignal::new(None),
            limits,
            dragging: RwSignal::new(None),
            minutes: RwSignal::new(0),
            focus_before: RwSignal::new(Focus::Workbench),
            in_front,
            rows,
            views: Rc::default(),
        }
    }

    fn list(&self) -> impl View + use<> {
        let config = self.common.config;
        let (rows, renaming) = (self.rows, self.renaming);
        let section = self.clone();
        let list = keyed_stack(
            move || {
                let renaming = renaming.get();
                let row = |row: Row| {
                    let renames = renaming.as_ref() == Some(&row);
                    (row, renames)
                };
                rows.get().into_iter().map(row).collect::<Vec<_>>()
            },
            |row| row.clone(),
            move |(row, renames)| section.row(row, renames),
        );
        let id = list.id();
        self.panel.list.set(Some(id));
        let panel = self.panel.clone();
        let section = self.clone();
        let selecting = self.clone();
        let focus = self.common.focus;
        list.accessible_role(Role::Tree)
            .accessible_label("Projects")
            .style(move |s| {
                navigable(s, &config.get())
                    .flex_col()
                    .width_full()
                    .min_width(0.0)
                    .line_height(1.8)
            })
            .on_event_cont(listener::FocusGained, move |_, _| {
                // The keys that are not for the list go where those of its panel do.
                let explorer = Focus::Panel(PanelKind::FileExplorer);
                let before = focus.get_untracked();
                if before != explorer {
                    selecting.focus_before.set(before);
                    focus.set(explorer);
                }
                selecting.select_some();
            })
            .on_event(listener::KeyDown, move |cx, event| {
                if section.key(event) {
                    cx.prevent_default();
                    EventPropagation::Stop
                } else {
                    EventPropagation::Continue
                }
            })
            .on_cleanup(move || {
                if panel.list.get_untracked() == Some(id) {
                    panel.list.set(None);
                }
            })
    }

    // -- what the user does --------------------------------------------------

    /// The project of the window tab, or the first row, unless a row is selected.
    fn select_some(&self) {
        let rows = self.rows.get_untracked();
        let selected = self.panel.selected.get_untracked();
        if selected.is_some_and(|selected| rows.contains(&selected)) {
            return;
        }
        let here = self.here.clone().map(Row::Project);
        let row = here.filter(|here| rows.contains(here));
        self.select(row.or_else(|| rows.first().cloned()));
    }

    fn select(&self, row: Option<Row>) {
        if let Some(view) = row.as_ref().and_then(|row| {
            let views = self.views.borrow();
            views.get(row).copied()
        }) {
            view.scroll_to(None);
        }
        self.panel.selected.set(row);
    }

    /// From the filter to the rows under it.
    fn go_to_list(&self) {
        self.panel.selected.set(None);
        self.panel.focus();
    }

    /// Opens the first thread that the filter leaves, or shows the project.
    fn open_first(&self) {
        let rows = self.rows.get_untracked();
        let is_thread = |row: &&Row| matches!(row, Row::Thread(..));
        if let Some(row) = rows.iter().find(is_thread).or(rows.first()) {
            self.open(row);
        }
    }

    /// What a click on the row and Enter do.
    fn open(&self, row: &Row) {
        match row {
            Row::Project(path) => self.show(path, ShowThread::Last),
            Row::Thread(path, id) => {
                self.show(path, ShowThread::Stored(id.to_string()));
            }
            Row::More(path) => self.show_more(path),
            Row::Note(..) => {}
        }
    }

    fn show(&self, path: &Path, then: ShowThread) {
        if self.here.as_deref() != Some(path) {
            // The user goes on where they were when they come back to this window tab.
            self.common.focus.set(self.focus_before.get_untracked());
        }
        let command = WindowCommand::ShowProject {
            path: path.to_path_buf(),
            then,
        };
        self.common.window_common.window_command.send(command);
    }

    fn show_more(&self, path: &Path) {
        let limits = self.limits;
        let limit = limits.with_untracked(|limits| limits.get(path).copied());
        let limit = limit.unwrap_or(SHOWN) + MORE;
        limits.update(|limits| {
            limits.insert(path.to_path_buf(), limit);
        });
        let known = Effect::untrack(|| self.data.threads.project(path));
        if known.threads.len() < limit
            && known.next.is_some()
            && let Some(panel) = self.data.panel_for(path, Some(self.tab))
        {
            panel.list_threads(path, true);
        }
    }

    fn remove(&self, path: &Path) {
        let command = WindowCommand::RemoveProject {
            path: path.to_path_buf(),
        };
        self.common.window_common.window_command.send(command);
    }

    /// The thread of the row. Reactive.
    fn info(&self, row: &Row) -> Option<ThreadInfo> {
        match row {
            Row::Thread(path, id) => self.data.threads.info(path, id),
            _ => None,
        }
    }

    fn start_rename(&self, row: &Row) {
        let info = Effect::untrack(|| self.info(row));
        if let Some(info) = info {
            set_text(&self.title, &info.thread.title);
            self.renaming.set(Some(row.clone()));
        }
    }

    fn end_rename(&self, rename: bool) {
        let Some(row) = self.renaming.get_untracked() else {
            return;
        };
        self.renaming.set(None);
        if rename
            && let Row::Thread(path, id) = &row
            && let Some(panel) = self.data.panel_for(path, Some(self.tab))
            && let Some(info) = self.data.thread(path, id)
        {
            let title = Effect::untrack(|| text_of(&self.title));
            panel.rename_thread(&info.thread.cwd, id, &title);
        }
        self.panel.focus();
    }

    fn archive(&self, row: &Row) {
        if let Row::Thread(path, id) = row
            && let Some(panel) = self.data.panel_for(path, Some(self.tab))
            && let Some(info) = self.data.thread(path, id)
        {
            panel.archive_thread(&info.thread.cwd, id);
        }
    }

    /// Handles a key while the list has the focus. Returns whether it was for the list.
    fn key(&self, event: &KeyboardEvent) -> bool {
        let Some(row) = self.panel.selected.get_untracked() else {
            return false;
        };
        let rows = self.rows.get_untracked();
        let at = rows.iter().position(|of| *of == row).unwrap_or(0);
        let used = |rows: &[Row]| rows.iter().find(|row| row.is_used()).cloned();
        let path = row.project();
        let is_project = matches!(row, Row::Project(_));
        let Key::Named(key) = &event.key else {
            return false;
        };
        if event.modifiers == Modifiers::ALT && is_project {
            match key {
                NamedKey::ArrowUp => self.data.move_by_one(path, false),
                NamedKey::ArrowDown => self.data.move_by_one(path, true),
                _ => return false,
            }
            return true;
        }
        if event.modifiers == Modifiers::SHIFT && *key == NamedKey::F10 {
            self.menu(&row);
            return true;
        }
        if !event.modifiers.is_empty() {
            return false;
        }
        match key {
            NamedKey::ArrowDown => {
                if let Some(next) = rows.get(at + 1..).and_then(used) {
                    self.select(Some(next));
                }
            }
            NamedKey::ArrowUp => {
                let before = rows.get(..at).unwrap_or_default().iter().rev();
                if let Some(before) = before.filter(|row| row.is_used()).next() {
                    self.select(Some(before.clone()));
                }
            }
            NamedKey::Home => self.select(rows.first().cloned()),
            NamedKey::End => {
                let last = rows.iter().rev().find(|row| row.is_used());
                self.select(last.cloned());
            }
            NamedKey::ArrowLeft if is_project => self.data.fold(path, true),
            NamedKey::ArrowLeft => self.select(Some(Row::Project(path.into()))),
            NamedKey::ArrowRight if is_project => self.data.fold(path, false),
            NamedKey::Enter => self.open(&row),
            NamedKey::ContextMenu => self.menu(&row),
            NamedKey::F2 => self.start_rename(&row),
            NamedKey::Delete if is_project => self.remove(path),
            NamedKey::Delete => self.archive(&row),
            _ => return false,
        }
        true
    }

    fn menu(&self, row: &Row) {
        let action = |act: fn(&Section, &Row)| {
            let (section, row) = (self.clone(), row.clone());
            move || act(&section, &row)
        };
        let menu = match row {
            Row::Project(path) => {
                let menu = Menu::new()
                    .item("New Thread", |i| {
                        i.action(action(|section, row| {
                            section.show(row.project(), ShowThread::New);
                        }))
                    })
                    .separator()
                    .item("Move Up", |i| {
                        i.action(action(|section, row| {
                            section.data.move_by_one(row.project(), false);
                        }))
                    })
                    .item("Move Down", |i| {
                        i.action(action(|section, row| {
                            section.data.move_by_one(row.project(), true);
                        }))
                    })
                    .item("Copy Path", |i| {
                        i.action(action(|_, row| {
                            let path = row.project().to_string_lossy();
                            SystemClipboard::new().put_string(path);
                        }))
                    })
                    .separator();
                let is_open = !self.data.tabs_of(path).is_empty();
                let menu = if is_open {
                    menu.item("Close Project", |i| {
                        i.action(action(|section, row| {
                            let command = WindowCommand::CloseProject {
                                path: row.project().to_path_buf(),
                            };
                            let window = &section.common.window_common;
                            window.window_command.send(command);
                        }))
                    })
                } else {
                    menu
                };
                menu.item("Remove from Projects", |i| {
                    i.action(action(|section, row| section.remove(row.project())))
                })
            }
            Row::Thread(..) => Menu::new()
                .item("Open", |i| i.action(action(Section::open)))
                .item("Rename", |i| i.action(action(Section::start_rename)))
                .item("Archive", |i| i.action(action(Section::archive))),
            Row::Note(..) | Row::More(_) => return,
        };
        Window::current().show_context_menu(menu, None);
    }

    // -- the rows ------------------------------------------------------------

    fn row(&self, row: Row, renames: bool) -> AnyView {
        let view = match &row {
            Row::Project(path) => self.project_row(path),
            Row::Thread(..) if renames => self.rename_row(),
            Row::Thread(..) => self.thread_row(&row),
            Row::Note(_, note) => return self.note_row(note),
            Row::More(_) => self.more_row(),
        };
        let id = view.id();
        self.views.borrow_mut().insert(row.clone(), id);
        let config = self.common.config;
        let selected = self.panel.selected;
        let (here, agent) = (self.here.clone(), self.agent.panel.active);
        let is_active = {
            let row = row.clone();
            Memo::new(move |_| match &row {
                Row::Project(path) => here.as_ref() == Some(path),
                Row::Thread(path, id) => {
                    here.as_ref() == Some(path)
                        && agent.get().id.with(|shown| shown.as_ref() == Some(id))
                }
                _ => false,
            })
        };
        let state = {
            let (section, row) = (self.clone(), row.clone());
            Memo::new(move |_| {
                section
                    .info(&row)
                    .map_or(ThreadState::Idle, |info| info.state())
            })
        };
        let (section, click, menu) = (self.clone(), row.clone(), row.clone());
        let (cleaned, views) = (row.clone(), self.views.clone());
        let on_menu = self.clone();
        if renames {
            return view.style(|s| s.width_full()).into_any();
        }
        view.style(move |s| {
            let config = config.get();
            let tint = match state.get() {
                ThreadState::Working => None,
                state => state_color(&config, state),
            };
            let is_selected = selected.with(|of| of.as_ref() == Some(&row));
            s.width_full()
                .min_width(0.0)
                .items_center()
                .gap(6.0)
                .padding_horiz(10.0)
                .border(1.0)
                .border_color(floem::peniko::Color::TRANSPARENT)
                .cursor(CursorStyle::Pointer)
                .apply_opt(tint, |s, tint| s.background(tint.multiply_alpha(0.12)))
                .apply_if(is_active.get(), |s| {
                    s.background(config.color(LapceColor::PANEL_CURRENT_BACKGROUND))
                })
                .apply_if(is_selected, |s| {
                    s.border_color(config.color(LapceColor::LAPCE_BORDER))
                })
                .hover(|s| {
                    s.background(config.color(LapceColor::PANEL_HOVERED_BACKGROUND))
                })
        })
        .on_event_stop(listener::Click, move |_, _| {
            section.panel.selected.set(Some(click.clone()));
            section.open(&click);
        })
        .on_event_stop(listener::SecondaryClick, move |_, _| {
            on_menu.panel.selected.set(Some(menu.clone()));
            on_menu.menu(&menu);
        })
        .on_cleanup(move || {
            let mut views = views.borrow_mut();
            // A row that is built again has another view by now.
            if views.get(&cleaned) == Some(&id) {
                views.remove(&cleaned);
            }
        })
        .into_any()
    }

    fn project_row(&self, path: &Path) -> AnyView {
        let config = self.common.config;
        let name = project_name(path);
        let is_folded = {
            let (data, path) = (self.data.clone(), path.to_path_buf());
            Memo::new(move |_| {
                let list = data.list();
                let project = list.iter().find(|project| project.path == path);
                project.is_some_and(|project| project.folded)
            })
        };
        let state = {
            let (data, path) = (self.data.clone(), path.to_path_buf());
            Memo::new(move |_| data.state(&path))
        };
        let is_missing = {
            let (data, path) = (self.data.clone(), path.to_path_buf());
            Memo::new(move |_| data.is_missing(&path))
        };
        let is_open = {
            let (data, path) = (self.data.clone(), path.to_path_buf());
            Memo::new(move |_| data.is_open(&path))
        };
        let fold = {
            let (data, path) = (self.data.clone(), path.to_path_buf());
            move || data.fold(&path, !is_folded.get_untracked())
        };
        let arrow = Svg::new(move || {
            config.get().ui_svg(match is_folded.get() {
                true => LapceIcons::ITEM_CLOSED,
                false => LapceIcons::ITEM_OPENED,
            })
        })
        .on_event_stop(listener::Click, move |_, _| fold())
        .style(move |s| {
            let config = config.get();
            let size = config.ui.icon_size() as f32;
            s.size(size, size)
                .flex_shrink(0.0)
                .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
        });
        let title = {
            let full = path.display().to_string();
            let name = name.clone();
            let label = Label::new(name).style(move |s| {
                let config = config.get();
                s.min_width(0.0)
                    .selectable(false)
                    .text_ellipsis()
                    .apply_if(is_open.get(), |s| s.font_bold())
                    .apply_if(is_missing.get(), |s| {
                        s.color(config.color(LapceColor::EDITOR_DIM))
                    })
            });
            tooltip_label(config, label, move || full.clone())
                .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0))
        };
        let new_thread = {
            let (section, path) = (self.clone(), path.to_path_buf());
            let label = format!("New Thread in {name}");
            clickable_icon(
                || LapceIcons::ADD,
                move || section.show(&path, ShowThread::New),
                || false,
                move || is_missing.get(),
                move || label.clone(),
                config,
            )
            .style(|s| s.flex_shrink(0.0))
        };
        let row = Stack::horizontal()
            .children((arrow, title, self.sign(state), new_thread))
            .semantics(move |node| {
                node.set_role(Role::TreeItem);
                let word = match is_missing.get() {
                    true => "missing",
                    false => state_name(state.get()),
                };
                node.set_label(format!("{name} ({word})"));
                node.set_level(1);
                node.set_expanded(!is_folded.get());
            });
        self.draggable(row, path)
    }

    /// Lets the row of the project be dragged to another place.
    fn draggable(&self, row: impl View + 'static, path: &Path) -> AnyView {
        let config = self.common.config;
        let dragging = self.dragging;
        // Whether it would go under this one, while another one is over it.
        let over: RwSignal<Option<bool>> = RwSignal::new(None);
        let row = row.into_any();
        let id = row.id();
        let is_lower = move |y: f64| {
            let height = id.size().map_or(0.0, |size| size.height);
            y > height / 2.0
        };
        let (from, to) = (path.to_path_buf(), path.to_path_buf());
        let data = self.data.clone();
        row.draggable()
            .on_event_stop(listener::DragStart, move |_, _| {
                dragging.set(Some(from.clone()));
            })
            .on_event_stop(listener::DragEnd, move |_, _| dragging.set(None))
            .on_event_stop(listener::DragCancel, move |_, _| dragging.set(None))
            .on_event_stop(listener::DragTargetMove, move |_, event| {
                if dragging.with_untracked(Option::is_some) {
                    let y = event.current_state.logical_point().y;
                    over.set(Some(is_lower(y)));
                }
            })
            .on_event_stop(listener::DragTargetLeave, move |_, _| over.set(None))
            .on_event(listener::DragTargetDrop, move |_, event| {
                over.set(None);
                let Some(dragged) = dragging.get_untracked() else {
                    return EventPropagation::Continue;
                };
                dragging.set(None);
                let y = event.current_state.logical_point().y;
                data.move_to(&dragged, &to, is_lower(y));
                EventPropagation::Stop
            })
            .style(move |s| {
                let line =
                    config.get().color(LapceColor::LAPCE_TAB_ACTIVE_UNDERLINE);
                match over.get() {
                    Some(true) => s.border_bottom(2.0).border_color(line),
                    Some(false) => s.border_top(2.0).border_color(line),
                    None => s,
                }
            })
            .into_any()
    }

    fn thread_row(&self, row: &Row) -> AnyView {
        let config = self.common.config;
        let info = {
            let (section, row) = (self.clone(), row.clone());
            Memo::new(move |_| section.info(&row))
        };
        let state = Memo::new(move |_| {
            info.with(|info| {
                info.as_ref().map_or(ThreadState::Idle, ThreadInfo::state)
            })
        });
        let title = Memo::new(move |_| {
            info.with(|info| {
                info.as_ref()
                    .map(|info| info.thread.title.clone())
                    .unwrap_or_default()
            })
        });
        let minutes = self.minutes;
        let age = move || {
            minutes.get();
            info.with(|info| {
                info.as_ref()
                    .map(|info| thread_age(&info.thread.updated_at, Utc::now()))
                    .unwrap_or_default()
            })
        };
        let title_view = Label::new(move || title.get()).style(move |s| {
            s.flex_grow(1.0)
                .flex_basis(0.0)
                .min_width(0.0)
                .selectable(false)
                .text_ellipsis()
                .apply_if(state.get() == ThreadState::Unread, |s| s.font_bold())
        });
        let age = Label::new(age).style(move |s| {
            s.flex_shrink(0.0)
                .selectable(false)
                .color(config.get().color(LapceColor::EDITOR_DIM))
        });
        Stack::horizontal()
            .children((self.sign(state), title_view, age))
            .semantics(move |node| {
                node.set_role(Role::TreeItem);
                let state = state_name(state.get());
                node.set_label(format!("{} ({state})", title.get()));
                node.set_level(2);
            })
            .style(|s| s.padding_left(16.0))
            .into_any()
    }

    /// The sign of a state, in a place that is as wide without one.
    fn sign(&self, state: Memo<ThreadState>) -> impl View + use<> {
        let config = self.common.config;
        let in_front = self.in_front;
        let color = move || {
            let config = config.get();
            state_color(&config, state.get())
                .unwrap_or(floem::peniko::Color::TRANSPARENT)
        };
        let is_working = move || state.get() == ThreadState::Working;
        let icon = Svg::new(move || {
            config.get().ui_svg(match state.get() {
                ThreadState::Failed => LapceIcons::ERROR,
                ThreadState::Waiting => LapceIcons::THREAD_WAITING,
                _ => LapceIcons::UNSAVED,
            })
        })
        .style(move |s| {
            s.size_full()
                .color(color())
                .apply_if(is_working(), |s| s.hide())
        });
        let turning = spinner(move || in_front.get() && is_working(), color)
            .style(move |s| s.size_full().apply_if(!is_working(), |s| s.hide()));
        Stack::new().children((icon, turning)).style(move |s| {
            let size = config.get().ui.icon_size() as f32 * 0.85;
            s.size(size, size).flex_shrink(0.0)
        })
    }

    fn rename_row(&self) -> AnyView {
        let config = self.common.config;
        let end = |rename| {
            let section = self.clone();
            Rc::new(move || section.end_rename(rename))
        };
        let left = self.clone();
        let input = TextInputBuilder::new()
            .key_focus(InputKeys {
                editor: self.title.clone(),
                enter: end(true),
                escape: end(false),
                down: Rc::new(|| {}),
            })
            .build_editor(self.title.clone())
            .semantics(|node| node.set_label("Thread title"))
            .on_event_cont(listener::FocusLost, move |_, _| {
                left.renaming.set(None);
            })
            .style(move |s| {
                s.width_full()
                    .border(1.0)
                    .border_radius(6.0)
                    .border_color(config.get().color(LapceColor::LAPCE_BORDER))
            });
        input.id().request_focus();
        input.into_any()
    }

    fn note_row(&self, note: &str) -> AnyView {
        let config = self.common.config;
        Label::new(note.to_string())
            .style(move |s| {
                s.width_full()
                    .min_width(0.0)
                    .padding_left(26.0)
                    .padding_right(10.0)
                    .text_wrap()
                    .selectable(false)
                    .color(config.get().color(LapceColor::EDITOR_DIM))
            })
            .into_any()
    }

    fn more_row(&self) -> AnyView {
        let config = self.common.config;
        Stack::horizontal()
            .children((
                Empty::new().style(|s| s.width(10.0)),
                Label::new("Show More").style(move |s| {
                    s.selectable(false)
                        .color(config.get().color(LapceColor::EDITOR_LINK))
                }),
            ))
            .accessible_role(Role::TreeItem)
            .accessible_label("Show More")
            .into_any()
    }
}

/// The keys of an input of one line: those that write go to its editor.
struct InputKeys {
    editor: EditorData,
    enter: Rc<dyn Fn()>,
    escape: Rc<dyn Fn()>,
    down: Rc<dyn Fn()>,
}

impl std::fmt::Debug for InputKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputKeys")
            .field("editor", &self.editor)
            .finish_non_exhaustive()
    }
}

impl KeyPressFocus for InputKeys {
    fn get_mode(&self) -> Mode {
        Mode::Insert
    }

    fn check_condition(&self, condition: Condition) -> bool {
        condition == Condition::ModalFocus
    }

    fn run_command(
        &self,
        command: &LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted {
        match &command.kind {
            CommandKind::Edit(EditCommand::InsertNewLine) => (self.enter)(),
            CommandKind::Focus(FocusCommand::ModalClose) => (self.escape)(),
            CommandKind::Move(MoveCommand::Down) => (self.down)(),
            CommandKind::Edit(_)
            | CommandKind::Move(_)
            | CommandKind::MultiSelection(_) => {
                return self.editor.run_command(command, count, mods);
            }
            _ => return CommandExecuted::No,
        }
        CommandExecuted::Yes
    }

    fn receive_char(&self, c: &str) {
        self.editor.receive_char(c);
    }

    fn ime_preedit(&self, text: &str, cursor: Option<(usize, usize)>) {
        self.editor.ime_preedit(text, cursor);
    }

    fn ime_commit(&self, text: &str) {
        self.editor.ime_commit(text);
    }
}
