//! The detail of an agent in the side panel: a summary, the time axis of tools, their inputs and
//! outputs.

use std::collections::HashMap;
use std::time::Duration;

use app_state::AppState;
use domain::{Agent, Call, Run, RunId, Step, Tokens, Tool, Verdict};
use gpui_kit::component::{
    ActiveTheme, Icon, Sizable, StyledExt, accordion::Accordion,
    description_list::DescriptionList, h_flex, tag::Tag, v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ui::{agent_color, dollars, message, seconds, tokens, tool_dot, tool_item};

use crate::timeline::{Range, call_bar};

pub struct AgentDetail {
    /// The run is read from the state, so the detail grows by itself while it runs.
    state: Entity<AppState>,
    run: RunId,
    step_ix: usize,
    agent_ix: usize,
    /// The expanded items by the list they are in.
    open: HashMap<SharedString, Vec<usize>>,
}

/// The agent, its step and its calls from one snapshot of the run.
struct Shown<'a> {
    step: &'a Step,
    agent: &'a Agent,
    calls: Vec<&'a Call>,
    color: Hsla,
}

impl AgentDetail {
    pub fn new(
        state: Entity<AppState>,
        run: RunId,
        step_ix: usize,
        agent_ix: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            run,
            step_ix,
            agent_ix,
            open: HashMap::new(),
        }
    }

    /// `None` when the run is gone meanwhile, such as after a switch of the workspace.
    fn shown<'a>(&self, run: Option<&'a Run>, cx: &App) -> Option<Shown<'a>> {
        let run = run?;
        let step = run.workflow.steps.get(self.step_ix)?;
        let calls = run.steps.get(self.step_ix)?.calls.iter();
        Some(Shown {
            step,
            agent: step.agents.get(self.agent_ix)?,
            calls: calls.filter(|call| call.agent == self.agent_ix).collect(),
            color: agent_color(&step.agents, self.agent_ix, cx),
        })
    }

    /// The name of the agent and the step for the header of the panel.
    pub fn title(&self, cx: &App) -> AnyElement {
        let state = self.state.read(cx);
        let Some(shown) = self.shown(state.find_run(&self.run), cx) else {
            return div().into_any_element();
        };
        h_flex()
            .gap_3()
            .child(
                h_flex()
                    .size_8()
                    .justify_center()
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().secondary)
                    .child(
                        Icon::new(assets::IconName::Bot)
                            .small()
                            .text_color(shown.color),
                    ),
            )
            .child(
                v_flex().child(shown.agent.name.clone()).child(
                    div()
                        .text_xs()
                        .font_normal()
                        .text_color(cx.theme().muted_foreground)
                        .child(shown.step.name.clone()),
                ),
            )
            .into_any_element()
    }

    /// One round: the verdict of a duel and the tools in the order in which the agent called them.
    fn round(
        &self,
        ix: usize,
        call: &Call,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let key = SharedString::from(format!("tools-{ix}"));
        let tools = call.tools.iter().enumerate().fold(
            self.accordion(key.clone(), cx),
            |accordion, (tool_ix, tool)| {
                let is_open = self.is_open(&key, tool_ix);
                let id = format!("output-{ix}-{tool_ix}");
                accordion.item(|item| tool_item(item, tool, id, is_open, cx))
            },
        );

        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(div().text_sm().font_semibold().child(format!(
                        "Round {} · {} tools",
                        ix + 1,
                        call.tools.len()
                    )))
                    .map(|this| {
                        if call.is_done {
                            this.children(verdict_tags(call.verdict))
                        } else {
                            this.child(
                                Tag::info().outline().small().child("Running"),
                            )
                        }
                    }),
            )
            .child(tools)
    }

    fn prompt(&self, shown: &Shown, cx: &Context<Self>) -> impl IntoElement + use<> {
        let key = SharedString::from("prompt");
        let system = format!(
            "You are the {} of the step “{}”. Support each claim with a file and a line.",
            shown.agent.name, shown.step.name
        );

        [("System", system), ("User", shown.step.description.clone())]
            .into_iter()
            .enumerate()
            .fold(
                self.accordion(key.clone(), cx),
                |accordion, (ix, (title, text))| {
                    accordion.item(|item| {
                        item.open(self.is_open(&key, ix))
                            .accessibility_label(title)
                            .title(div().text_xs().child(title))
                            .child(div().text_sm().child(text))
                    })
                },
            )
    }

    fn is_open(&self, key: &SharedString, ix: usize) -> bool {
        self.open.get(key).is_some_and(|open| open.contains(&ix))
    }

    /// An accordion that keeps its expanded items under `key`.
    fn accordion(&self, key: SharedString, cx: &Context<Self>) -> Accordion {
        let view = cx.entity();
        Accordion::new(key.clone())
            .small()
            .multiple(true)
            .h_auto()
            .on_toggle_click(move |open, _, cx| {
                view.update(cx, |this, cx| {
                    let state = this.state.read(cx);
                    state
                        .note("toggle rows of the agent", format!("{key} {open:?}"));
                    this.open.insert(key.clone(), open.to_vec());
                    cx.notify();
                });
            })
    }
}

impl Render for AgentDetail {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = self.state.read(cx);
        let Some(shown) = self.shown(state.find_run(&self.run), cx) else {
            return message("The run is not loaded any more.", cx);
        };
        let heading =
            |text: &'static str| div().text_sm().font_semibold().child(text);

        v_flex()
            .w_full()
            .gap_5()
            .pb_4()
            .child(div().text_sm().child(summary(&shown)))
            .child(
                v_flex()
                    .gap_2()
                    .child(heading("Timeline"))
                    .child(timeline(&shown, cx)),
            )
            .children(
                shown
                    .calls
                    .iter()
                    .enumerate()
                    .map(|(ix, call)| self.round(ix, call, cx)),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(heading("Prompt"))
                    .child(self.prompt(&shown, cx)),
            )
            .into_any_element()
    }
}

fn summary(shown: &Shown) -> impl IntoElement + use<> {
    let calls = || shown.calls.iter();
    let spent: Tokens = calls().map(|call| call.tokens).sum();
    let time: Duration = calls().map(|call| call.elapsed).sum();
    let cost: f64 = calls().map(|call| call.cost_usd).sum();
    let tools: usize = calls().map(|call| call.tools.len()).sum();
    let cache = 100 * spent.cached / (spent.input + spent.cached).max(1);

    DescriptionList::vertical()
        .small()
        .bordered(false)
        .columns(4)
        .item("Model", shown.agent.model.clone(), 1)
        .item("Effort", shown.agent.effort.clone(), 1)
        .item("Time", seconds(time), 1)
        .item("Cost", dollars(cost), 1)
        .item("Tokens", tokens(spent), 1)
        .item("Cache", format!("{cache} %"), 1)
        .item("Rounds", calls().len().to_string(), 1)
        .item("Tools", tools.to_string(), 1)
}

/// The axis over all rounds of the agent, from the first to the last.
fn timeline(shown: &Shown, cx: &App) -> impl IntoElement + use<> {
    let start = shown
        .calls
        .first()
        .map_or(Duration::ZERO, |call| call.start);
    let end = shown.calls.last().map_or(start, |call| call.end());
    let range = Range {
        start,
        length: end.saturating_sub(start),
    };

    v_flex()
        .gap_1()
        .child(
            div()
                .relative()
                .w_full()
                .h(px(24.))
                .rounded(cx.theme().radius)
                .bg(cx.theme().muted.opacity(0.5))
                .children(
                    shown
                        .calls
                        .iter()
                        .flat_map(|call| call_bar(call, range, shown.color, cx)),
                ),
        )
        .child(h_flex().gap_3().text_xs().children(
            [Tool::Read, Tool::Grep, Tool::Bash, Tool::StructuredOutput].map(
                |tool| {
                    h_flex()
                        .gap_1()
                        .text_color(cx.theme().muted_foreground)
                        .child(tool_dot(tool, cx))
                        .child(tool.name())
                },
            ),
        ))
}

fn verdict_tags(verdict: Verdict) -> Vec<Tag> {
    [
        (Tag::secondary(), verdict.proposed, "proposed"),
        (Tag::success(), verdict.agreed, "agreed"),
        (Tag::danger(), verdict.objected, "objected"),
        (Tag::info(), verdict.accepted, "accepted"),
    ]
    .into_iter()
    .filter(|(_, count, _)| *count > 0)
    .map(|(tag, count, label)| {
        tag.small().outline().child(format!("{count} {label}"))
    })
    .collect()
}
