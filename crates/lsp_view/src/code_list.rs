//! What is wrong in the code of the folder that is worked over, by files. There can be thousands of
//! rows, so only those in sight are drawn.

use std::collections::HashSet;

use gpui_kit::component::{
    ActiveTheme, Icon, IconName, IndexPath, Selectable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    list::{List, ListDelegate, ListItem, ListState},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, Hsla, InteractiveElement,
    IntoElement, ParentElement, Pixels, Render, SharedString,
    StatefulInteractiveElement, Styled, TestSupportExt, Window, assets, div, px,
};
use lsp::{CodeProblem, FileProblems, Servers, Severity};
use ui::message;
use window::WindowState;

/// All rows have the same height, the list needs it.
const ROW_HEIGHT: Pixels = px(26.);

/// What the buttons above the list turn on and off.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Errors,
    Warnings,
    /// Hints and what is only to be known.
    Notes,
}

impl Kind {
    fn of(severity: Severity) -> Self {
        match severity {
            Severity::Error => Self::Errors,
            Severity::Warning => Self::Warnings,
            Severity::Info | Severity::Hint => Self::Notes,
        }
    }

    fn icon(self) -> assets::IconName {
        match self {
            Self::Errors => assets::IconName::CircleX,
            Self::Warnings => assets::IconName::TriangleAlert,
            Self::Notes => assets::IconName::Info,
        }
    }

    fn color(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Self::Errors => theme.danger,
            Self::Warnings => theme.warning,
            Self::Notes => theme.info,
        }
    }
}

pub(crate) struct CodeList {
    state: Entity<WindowState>,
    servers: Entity<Servers>,
    list: Entity<ListState<Rows>>,
    /// The number of the problems that are in the list.
    version: usize,
}

impl CodeList {
    pub fn new(
        state: Entity<WindowState>,
        servers: Entity<Servers>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&servers, |this, servers, cx| {
            let version = servers.read(cx).problems().version;
            if this.version != version {
                this.version = version;
                this.update_rows(cx);
            }
        })
        .detach();
        let mut rows = Rows {
            state: state.clone(),
            servers: servers.clone(),
            hidden: vec![Kind::Notes],
            collapsed: HashSet::new(),
            shown: Vec::new(),
            selected: None,
        };
        rows.update(cx);
        Self {
            version: servers.read(cx).problems().version,
            state,
            servers,
            list: cx.new(|cx| ListState::new(rows, window, cx)),
        }
    }

    fn update_rows(&mut self, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| {
            list.delegate_mut().update(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// Whether there are no rows, so that the page can give the place to something else.
    pub fn is_empty(&self, cx: &App) -> bool {
        self.list.read(cx).delegate().shown.is_empty()
    }

    /// The button with the number of those of one kind, which shows and hides them.
    fn switch(
        &self,
        id: &'static str,
        kind: Kind,
        count: usize,
        tooltip: &'static str,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_shown = !self.list.read(cx).delegate().hidden.contains(&kind);
        Button::new(id)
            .ghost()
            .xsmall()
            .icon(Icon::new(kind.icon()).text_color(kind.color(cx)))
            .label(count.to_string())
            .selected(is_shown)
            .tooltip(tooltip)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.state.read(cx).note("toggle problems of a kind", id);
                this.list.update(cx, |list, _| {
                    let hidden = &mut list.delegate_mut().hidden;
                    if is_shown {
                        hidden.push(kind);
                    } else {
                        hidden.retain(|it| *it != kind);
                    }
                });
                this.update_rows(cx);
            }))
    }
}

impl Render for CodeList {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let problems = self.servers.read(cx).problems();
        let (errors, warnings) = (problems.errors, problems.warnings);
        let notes = problems.notes;
        let is_empty = self.is_empty(cx);
        let empty = match errors + warnings + notes {
            0 => "The language servers report nothing.",
            _ => "The problems that there are, are hidden by the buttons above.",
        };
        v_flex()
            .size_full()
            .gap_2()
            .child(
                h_flex()
                    .gap_1()
                    .child(div().flex_1().font_semibold().child("In the code"))
                    .child(self.switch(
                        "show-errors",
                        Kind::Errors,
                        errors,
                        "Show or hide errors",
                        cx,
                    ))
                    .child(self.switch(
                        "show-warnings",
                        Kind::Warnings,
                        warnings,
                        "Show or hide warnings",
                        cx,
                    ))
                    .child(self.switch(
                        "show-notes",
                        Kind::Notes,
                        notes,
                        "Show or hide hints and notes",
                        cx,
                    )),
            )
            .child(if is_empty {
                message(empty, cx)
            } else {
                div()
                    .flex_1()
                    .min_h_0()
                    .child(List::new(&self.list).size_full())
                    .into_any_element()
            })
    }
}

/// By the places in the problems of the state.
#[derive(Clone, Copy)]
enum Row {
    /// With the number of its rows that are not hidden.
    File(usize, usize),
    /// The number is its order in the whole list, for its id.
    Problem(usize, usize, usize),
}

struct Rows {
    state: Entity<WindowState>,
    servers: Entity<Servers>,
    hidden: Vec<Kind>,
    /// The files whose problems are hidden.
    collapsed: HashSet<String>,
    shown: Vec<Row>,
    selected: Option<IndexPath>,
}

impl Rows {
    fn update(&mut self, cx: &App) {
        self.shown.clear();
        let mut number = 0;
        let files = &self.servers.read(cx).problems().files;
        for (file_ix, file) in files.iter().enumerate() {
            let items = file.items.iter().enumerate();
            let shown = items
                .filter(|(_, it)| !self.hidden.contains(&Kind::of(it.severity)));
            let shown: Vec<_> = shown.map(|(ix, _)| ix).collect();
            if shown.is_empty() {
                continue;
            }
            self.shown.push(Row::File(file_ix, shown.len()));
            if !self.collapsed.contains(&file.path) {
                for ix in shown {
                    self.shown.push(Row::Problem(file_ix, ix, number));
                    number += 1;
                }
            }
        }
    }

    /// A click hides its problems.
    fn file(
        &self,
        ix: usize,
        file: &FileProblems,
        count: usize,
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        let (folder, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
        let chevron = if self.collapsed.contains(&file.path) {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        };
        let muted = theme.muted_foreground;
        h_flex()
            .id(("problem-file", ix))
            .test_support()
            .size_full()
            .gap_1()
            .text_sm()
            .child(Icon::new(chevron).size_4().text_color(muted))
            .child(ui::file_icon(&file.path, cx).size_4())
            .child(div().flex_shrink_0().child(name.to_string()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(muted)
                    .child(folder.to_string()),
            )
            .child(div().text_xs().text_color(muted).child(count.to_string()))
            .into_any_element()
    }

    /// A click leads to its place. The tooltip has the whole of a longer message.
    fn problem(number: usize, problem: &CodeProblem, cx: &App) -> AnyElement {
        let kind = Kind::of(problem.severity);
        let at = problem.range.start;
        let place = format!("{}:{}", at.line + 1, at.column + 1);
        let first = problem.message.lines().next().unwrap_or_default();
        let source = [problem.source.as_deref(), problem.code.as_deref()];
        let source: Vec<_> = source.into_iter().flatten().collect();
        let whole = SharedString::from(problem.message.clone());
        h_flex()
            .id(("code-problem", number))
            .test_support()
            .size_full()
            .gap_2()
            .pl_5()
            .text_sm()
            .child(Icon::new(kind.icon()).small().text_color(kind.color(cx)))
            .child(div().flex_1().min_w_0().truncate().child(first.to_string()))
            .child(message(source.join(" "), cx))
            .child(message(place, cx))
            .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
            .into_any_element()
    }
}

impl ListDelegate for Rows {
    type Item = ListItem;

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.shown.len()
    }

    fn item_accessibility_label(
        &self,
        ix: IndexPath,
        cx: &App,
    ) -> Option<SharedString> {
        let files = &self.servers.read(cx).problems().files;
        Some(match *self.shown.get(ix.row)? {
            Row::File(file, _) => files.get(file)?.path.clone().into(),
            Row::Problem(file, item, _) => {
                files.get(file)?.items.get(item)?.message.clone().into()
            }
        })
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let files = &self.servers.read(cx).problems().files;
        let content = match *self.shown.get(ix.row)? {
            Row::File(file, count) => self.file(file, files.get(file)?, count, cx),
            Row::Problem(file, item, number) => {
                let problem = files.get(file)?.items.get(item)?;
                Self::problem(number, problem, cx)
            }
        };
        let item = ListItem::new(ix.row)
            .w_full()
            .h(ROW_HEIGHT)
            .py_0()
            .pl_1()
            // The scrollbar is over the end of the row.
            .pr_3()
            .rounded(cx.theme().radius)
            .child(content);
        Some(item)
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = ix;
    }

    /// A click or the key Enter: hides the problems of a file, or goes to the place of one.
    fn confirm(
        &mut self,
        _: bool,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        let row = self.selected.and_then(|ix| self.shown.get(ix.row));
        let Some(row) = row.copied() else { return };
        let (Row::File(file, _) | Row::Problem(file, ..)) = row;
        let state = self.state.read(cx);
        let Some(file) = self.servers.read(cx).problems().files.get(file) else {
            return;
        };
        let path = file.path.clone();
        match row {
            Row::File(..) => {
                state.note("toggle problems of a file", &path);
                if !self.collapsed.remove(&path) {
                    self.collapsed.insert(path);
                }
                self.update(cx);
                cx.notify();
            }
            Row::Problem(_, item, _) => {
                let Some(problem) = file.items.get(item).cloned() else {
                    return;
                };
                self.state.update(cx, |state, cx| {
                    state.open_problem(&path, &problem, cx);
                });
            }
        }
    }
}
