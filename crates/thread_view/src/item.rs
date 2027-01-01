//! One item of a conversation. Each is a view of its own, so the change of one leaves the others alone.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::text::TextViewState;
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable,
    alert::Alert,
    button::{Button, ButtonVariants},
    h_flex,
    spinner::Spinner,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, AnyView, App, AppContext, Context, Div, Entity, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Subscription, TestSupportExt, Window,
    assets, div,
};
use transcript::{
    FileEdit, Item, ItemContent, Subagent, ToolState, ToolUse, TurnEnd,
};
use ui::{dollars, line_counts, markdown, message, seconds};
use window::WindowState;

use crate::output::{OnToggle, Output, Part};

/// After this long a running tool shows how long it has been running.
const LONG: Duration = Duration::from_secs(10);

/// So many files of a turn are in sight before the user wants all of them.
const FILES: usize = 5;

/// What a tool is called with fits on its row up to this length.
const SHORT: usize = 40;

pub(crate) struct ItemView {
    app: Entity<WindowState>,
    item: Arc<Item>,
    /// The folder of the thread, paths in it are shown without it.
    cwd: Arc<Path>,
    /// Claude is working, so a tool without a result runs. Otherwise it waits for the user.
    is_working: bool,
    /// A tool, a subagent or thoughts are shown whole.
    is_open: bool,
    /// The parsed Markdown. It is made when the item is drawn for the first time.
    text: Option<Text>,
    input: Output,
    output: Output,
    /// The items of a subagent, made when it is opened.
    inside: Vec<Entity<ItemView>>,
    on_toggle: OnToggle,
}

struct Text {
    state: Entity<TextViewState>,
    _watch: Subscription,
}

impl ItemView {
    pub(crate) fn new(
        app: Entity<WindowState>,
        item: Arc<Item>,
        cwd: Arc<Path>,
        is_working: bool,
        on_toggle: OnToggle,
    ) -> Self {
        Self {
            app,
            item,
            cwd,
            is_working,
            is_open: false,
            text: None,
            input: Output::new(on_toggle.clone()),
            output: Output::new(on_toggle.clone()),
            inside: Vec::new(),
            on_toggle,
        }
    }

    pub(crate) fn update_item(
        &mut self,
        item: &Arc<Item>,
        is_working: bool,
        cx: &mut Context<Self>,
    ) {
        let was_working = std::mem::replace(&mut self.is_working, is_working);
        let old = std::mem::replace(&mut self.item, item.clone());
        if Arc::ptr_eq(&old, item) && was_working == is_working {
            return;
        }
        match (&old.content, &item.content) {
            (ItemContent::Assistant(_), ItemContent::Assistant(text))
            | (ItemContent::Thinking(_), ItemContent::Thinking(text)) => {
                // The text parses only what was added, in the background, and says when it is done.
                // Until then there is nothing new to draw.
                if let Some(shown) = &self.text {
                    shown.state.update(cx, |state, cx| state.set_text(text, cx));
                }
            }
            (ItemContent::Subagent(_), ItemContent::Subagent(agent)) => {
                for (view, item) in self.inside.iter().zip(&agent.items) {
                    view.update(cx, |view, cx| {
                        view.update_item(item, is_working, cx);
                    });
                }
                cx.notify();
            }
            (old, new) => {
                let runs = |content: &ItemContent| matches!(content, ItemContent::Tool(tool) if tool.state == ToolState::Running);
                if old != new || (was_working != is_working && runs(new)) {
                    cx.notify();
                }
            }
        }
    }

    fn toggle(&mut self, what: &str, cx: &mut Context<Self>) {
        (self.on_toggle.clone())(cx);
        self.is_open = !self.is_open;
        let detail = format!("{}, {}", self.item.id, self.is_open);
        self.app.read(cx).note(&format!("toggle {what}"), detail);
        if !self.is_open {
            self.input.close();
            self.output.close();
        }
        cx.notify();
    }

    fn id(&self, prefix: &str) -> SharedString {
        format!("{prefix}-{}", self.item.id).into()
    }

    fn markdown(&mut self, text: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.text.get_or_insert_with(|| {
            let state = cx.new(|cx| TextViewState::markdown(text, cx));
            Text {
                // Its height is another one, which is for the list to know.
                _watch: cx.observe(&state, |_, _, cx| cx.notify()),
                state,
            }
        });
        // Only words that are added fade in, what the text begins with is there at once.
        markdown(&shown.state).stream_fade(self.is_working)
    }

    /// The row that opens and closes the rest of the item.
    fn head(&self, what: &'static str, cx: &Context<Self>) -> Stateful<Div> {
        h_flex()
            .id(self.id(what))
            .w_full()
            .h_8()
            .gap_2()
            .px_3()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(what, cx)))
    }

    fn thinking(&mut self, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let color = cx.theme().muted_foreground;
        let head = self
            .head("thinking", cx)
            .h_auto()
            .text_sm()
            .text_color(color)
            .child(Icon::new(chevron(self.is_open)).small())
            .child("Thoughts")
            .test_support();
        let body = self.is_open.then(|| {
            div()
                .w_full()
                .pl_9()
                .pr_3()
                .text_sm()
                .text_color(color)
                .child(self.markdown(text, cx))
        });
        v_flex()
            .w_full()
            .gap_1()
            .child(head)
            .children(body)
            .into_any_element()
    }

    /// A tool on one row, a click shows its output below it.
    fn tool(&self, tool: &ToolUse, cx: &Context<Self>) -> AnyElement {
        let icon = match tool.name.as_str() {
            "Bash" => Icon::new(IconName::SquareTerminal),
            "Grep" | "Glob" | "WebSearch" => Icon::new(IconName::Search),
            "Read" => Icon::new(assets::IconName::FileText),
            "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => {
                Icon::new(assets::IconName::Pencil)
            }
            "WebFetch" => Icon::new(assets::IconName::Globe),
            _ => Icon::new(assets::IconName::Wrench),
        };
        let folder = format!("{}/", self.cwd.display());
        let subject = tool.subject.lines().next().unwrap_or_default();
        let subject = subject.strip_prefix(&folder).unwrap_or(subject);
        // What an edit was called with and what it says are both in its diff.
        let edit = tool.edit.as_ref();
        if let Some(edit) = edit.filter(|it| it.texts.is_some()) {
            let head = Self::file_row(self.id("tool"), edit, cx)
                .tooltip(does("Show what this call has changed"))
                .child(icon.small().text_color(cx.theme().muted_foreground))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_sm()
                        .child(tool_name(&tool.name).to_string()),
                )
                .child(Self::path(subject, cx))
                .children(
                    edit.lines
                        .map(|lines| line_counts(lines.added, lines.removed, cx)),
                )
                .test_support();
            return framed(cx).child(head).into_any_element();
        }
        let head = self.call(
            self.head("tool", cx),
            icon,
            (tool_name(&tool.name), subject),
            (tool.state, tool.elapsed),
            cx,
        );
        let part = match tool.name.as_str() {
            "Bash" => Part::End,
            _ => Part::Start,
        };
        let body = self.is_open.then(|| {
            // A long command is cut off on the row, and the other parameters are only here.
            let is_whole = tool.input == tool.subject && tool.input.len() <= SHORT;
            let input = (!tool.input.is_empty() && !is_whole).then(|| {
                let text = (tool.input.as_str(), "text", Part::Start);
                self.input.element(
                    "input",
                    text,
                    |view: &mut Self| &mut view.input,
                    cx,
                )
            });
            let output = match &tool.output {
                Some(output) if output.trim().is_empty() => {
                    message("The output is empty.", cx)
                }
                Some(output) => {
                    let text = (output.as_str(), tool.language.as_str(), part);
                    self.output.element(
                        "output",
                        text,
                        |view: &mut Self| &mut view.output,
                        cx,
                    )
                }
                None if tool.state == ToolState::Stopped => {
                    message("Stopped before it ended.", cx)
                }
                None => message("There is no output yet.", cx),
            };
            Self::body(cx).children(input).child(output).test_support()
        });
        framed(cx).child(head).children(body).into_any_element()
    }

    /// A row that opens the diff of the edit.
    fn file_row(
        id: SharedString,
        edit: &FileEdit,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let edit = edit.clone();
        h_flex()
            .id(id)
            .w_full()
            .h_8()
            .gap_2()
            .px_3()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                let (app, cwd) = (this.app.clone(), this.cwd.clone());
                app.update(cx, |state, cx| state.open_edit(&cwd, &edit, cx));
            }))
    }

    /// The end of a turn: the files that it has changed, and its numbers.
    fn turn_end(&self, end: &TurnEnd, cx: &Context<Self>) -> AnyElement {
        let numbers = numbers(end);
        let numbers =
            (!numbers.is_empty()).then(|| div().px_3().child(message(numbers, cx)));
        v_flex()
            .id(self.id("end"))
            .test_support()
            .w_full()
            .gap_2()
            .when(!end.edits.is_empty(), |this| {
                this.child(self.edits(&end.edits, cx))
            })
            .children(numbers)
            .into_any_element()
    }

    fn edits(&self, edits: &[FileEdit], cx: &Context<Self>) -> Div {
        let title = match edits.len() {
            1 => "1 file changed".to_string(),
            count => format!("{count} files changed"),
        };
        let count = if self.is_open {
            edits.len()
        } else {
            edits.len().min(FILES)
        };
        let rows = edits.iter().take(count).enumerate().map(|(ix, edit)| {
            let id = SharedString::from(format!("edit-{}-{ix}", self.item.id));
            let path = edit.path.strip_prefix(&self.cwd).unwrap_or(&edit.path);
            let row = match edit.texts {
                Some(_) => Self::file_row(id, edit, cx)
                    .tooltip(does("Show what this turn has changed in the file"))
                    .hover(|this| this.bg(cx.theme().accent)),
                None => h_flex().id(id).w_full().h_8().gap_2().px_3().tooltip(does(
                    "There is no diff, the conversation does not have the text of the file",
                )),
            };
            row.border_t_1()
                .border_color(cx.theme().border)
                .child(Self::path(&path.to_string_lossy(), cx))
                .when(edit.is_new, |this| this.child(message("new", cx)))
                .when(edit.texts.is_none(), |this| {
                    this.child(message("no diff", cx))
                })
                .children(edit.lines.map(|lines| line_counts(lines.added, lines.removed, cx)))
                .test_support()
        });
        let label = if self.is_open {
            "Show fewer".to_string()
        } else {
            format!("Show all {} files", edits.len())
        };
        let all = (edits.len() > FILES).then(|| {
            div()
                .px_2()
                .py_1()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(
                    Button::new(self.id("all-edits"))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .tooltip(
                            "Show all the changed files, or only the first ones",
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle("edits", cx);
                        })),
                )
        });
        framed(cx)
            .child(
                div()
                    .id(self.id("edits"))
                    .px_3()
                    .py_1()
                    .text_sm()
                    .tooltip(does(
                        "What Claude has changed by its tools for files. It is not known what \
                         commands have changed.",
                    ))
                    .child(title),
            )
            .children(rows)
            .children(all)
    }

    /// The name of a file or another subject of a tool, over all the space that is left.
    fn path(text: &str, cx: &App) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_xs()
            .font_family(cx.theme().mono_font_family.clone())
            .text_color(cx.theme().muted_foreground)
            .child(text.to_string())
    }

    /// The row of a subagent, a click shows what it said and did.
    fn subagent(&mut self, agent: &Subagent, cx: &mut Context<Self>) -> AnyElement {
        let head = self.call(
            self.head("subagent", cx),
            Icon::new(IconName::Bot),
            (&agent.name, &agent.task),
            (agent.state, None),
            cx,
        );
        let body = self.is_open.then(|| {
            for item in &agent.items[self.inside.len().min(agent.items.len())..] {
                let view = cx.new(|_| {
                    Self::new(
                        self.app.clone(),
                        item.clone(),
                        self.cwd.clone(),
                        self.is_working,
                        self.on_toggle.clone(),
                    )
                });
                cx.observe(&view, |_, _, cx| cx.notify()).detach();
                self.inside.push(view);
            }
            // What it says in the end is its last item. In a stored conversation its items are
            // read on their own and need not be here.
            let report = agent.report.as_deref();
            let report = report.filter(|_| agent.items.is_empty());
            let report =
                report.map(|report| self.markdown(report, cx).into_any_element());
            Self::body(cx)
                .child(message(agent.prompt.clone(), cx))
                .children(self.inside.clone())
                .children(report)
                .test_support()
        });
        framed(cx).child(head).children(body).into_any_element()
    }

    /// The icon, what it is and to what, and how it goes.
    fn call(
        &self,
        head: Stateful<Div>,
        icon: Icon,
        (name, subject): (&str, &str),
        (state, elapsed): (ToolState, Option<Duration>),
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_running = state == ToolState::Running && self.is_working;
        let long = elapsed.filter(|elapsed| is_running && *elapsed >= LONG);
        head.child(icon.small().text_color(theme.muted_foreground))
            .child(div().flex_shrink_0().text_sm().child(name.to_string()))
            .child(Self::path(subject, cx))
            .children(long.map(|elapsed| message(seconds(elapsed), cx)))
            .when(is_running, |this| this.child(Spinner::new().xsmall()))
            .map(|this| match state {
                ToolState::Failed => this.child(
                    Icon::new(IconName::Close).small().text_color(theme.danger),
                ),
                ToolState::Stopped => this.child(message("Stopped", cx)),
                ToolState::Running | ToolState::Done => this,
            })
            .test_support()
    }

    fn body(cx: &App) -> Stateful<Div> {
        v_flex()
            .id("body")
            .w_full()
            .gap_2()
            .p_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .text_sm()
    }
}

impl Render for ItemView {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let item = self.item.clone();
        match &item.content {
            ItemContent::User(text) => div()
                .w_full()
                .px_3()
                .py_2()
                .rounded(cx.theme().radius)
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().secondary)
                .text_sm()
                .child(text.clone())
                .into_any_element(),
            ItemContent::Assistant(text) => div()
                .id(self.id("answer"))
                .test_support()
                .w_full()
                .px_3()
                .text_sm()
                .child(self.markdown(text, cx))
                .into_any_element(),
            ItemContent::Thinking(text) => self.thinking(text, cx),
            ItemContent::Tool(tool) => self.tool(tool, cx),
            ItemContent::Subagent(agent) => self.subagent(agent, cx),
            ItemContent::TurnEnd(end) => self.turn_end(end, cx),
            ItemContent::Error(text) => Alert::error(self.id("error"), text.clone())
                .title("The thread failed")
                .into_any_element(),
            ItemContent::Stopped => div()
                .px_3()
                .child(message("Stopped by you", cx))
                .into_any_element(),
        }
    }
}

/// The tooltip that says what a click does, or what something is.
pub(crate) fn does(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

fn framed(cx: &App) -> Div {
    v_flex()
        .w_full()
        .overflow_hidden()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().muted)
}

/// How long the turn took and what it cost, as far as it is known.
fn numbers(end: &TurnEnd) -> String {
    let parts = [end.elapsed.map(seconds), end.cost_usd.map(dollars)];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// `mcp__host__read_ticket` is the tool `read_ticket` of the server `host`.
fn tool_name(name: &str) -> &str {
    let of_server = name.strip_prefix("mcp__");
    of_server
        .and_then(|rest| rest.split_once("__"))
        .map_or(name, |(_, tool)| tool)
}

pub(crate) fn chevron(is_open: bool) -> IconName {
    if is_open {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    }
}

#[cfg(test)]
mod tests {
    use super::tool_name;

    #[test]
    fn a_tool_of_a_server_has_only_its_own_name() {
        assert_eq!(tool_name("mcp__host__read_ticket"), "read_ticket");
        assert_eq!(tool_name("Bash"), "Bash");
        assert_eq!(tool_name("mcp__odd"), "mcp__odd");
    }
}
