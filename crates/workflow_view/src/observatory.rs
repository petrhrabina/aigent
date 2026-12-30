//! The Observatory: when each step and agent ran, what it cost and how many tokens it used.

use std::time::Duration;

use domain::{Agent, Run, State, Step, StepRun, Tokens};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    chart::AreaChart,
    collapsible::Collapsible,
    h_flex,
    table::{
        Table, TableBody, TableCell, TableFooter, TableHead, TableHeader, TableRow,
    },
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, ClickEvent, Context, InteractiveElement, IntoElement, ParentElement,
    Pixels, StatefulInteractiveElement, Styled, Window, div, px, relative,
};
use ui::{agent_color, dollars, seconds, tokens};

use crate::WorkflowView;
use crate::timeline::{Range, call_bar};

const LABEL_WIDTH: Pixels = px(200.);
const TIME_WIDTH: Pixels = px(68.);
const COST_WIDTH: Pixels = px(60.);
const SHARE_WIDTH: Pixels = px(48.);
const TOKENS_WIDTH: Pixels = px(136.);
/// A narrower table would squeeze the time axis, so it rather scrolls to the side.
const MIN_WIDTH: Pixels = px(800.);
const ROW_HEIGHT: Pixels = px(24.);
/// Of how many points the curve of the price is.
const COST_POINTS: u32 = 80;

/// The columns of numbers to the right of the axis.
#[derive(Default)]
struct Numbers {
    time: Duration,
    cost_usd: f64,
    tokens: Tokens,
}

impl WorkflowView {
    pub(crate) fn observatory(
        &self,
        run: &Run,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_open = self.observatory_open;

        Collapsible::new()
            .w_full()
            .gap_2()
            .open(is_open)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("toggle-observatory")
                            .ghost()
                            .small()
                            .icon(chevron(is_open))
                            .label("Observatory")
                            .tooltip(
                                "Show or hide when each step ran and what it cost",
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.observatory_open = !this.observatory_open;
                                this.note(
                                    "toggle observatory",
                                    this.observatory_open,
                                    cx,
                                );
                                cx.notify();
                            })),
                    )
                    .when(is_open, |this| this.child(self.toolbar(run, cx))),
            )
            .content(
                div()
                    .w_full()
                    // The place for the scrollbar, so that it does not cover the last row.
                    .pb_4()
                    .overflow_x_scrollbar()
                    .child(self.table(run, cx)),
            )
    }

    fn toolbar(&self, run: &Run, cx: &Context<Self>) -> impl IntoElement + use<> {
        let steps = &run.workflow.steps;
        let selected = self.selected_step.map(|ix| steps[ix].name.clone());
        let count = steps.len();

        h_flex()
            .flex_1()
            .gap_1()
            .when_some(selected, |this, name| {
                this.child(
                    Button::new("clear-filter")
                        .xsmall()
                        .outline()
                        .icon(IconName::Close)
                        .label(name)
                        .tooltip("Show all steps")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.note("clear the step filter", "", cx);
                            this.selected_step = None;
                            cx.notify();
                        })),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("expand-all")
                    .xsmall()
                    .ghost()
                    .label("Expand all")
                    .tooltip("Show the agents of all steps")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.note("expand all steps", "", cx);
                        this.collapsed_steps.clear();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("collapse-all")
                    .xsmall()
                    .ghost()
                    .label("Collapse all")
                    .tooltip("Hide the agents of all steps")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.note("collapse all steps", "", cx);
                        this.collapsed_steps = (0..count).collect();
                        cx.notify();
                    })),
            )
    }

    /// The whole run, or only the selected step over the whole width of the axis.
    fn range(&self, run: &Run) -> Range {
        match self.selected_step.map(|ix| &run.steps[ix]) {
            Some(step) => Range {
                start: step.start,
                length: step.elapsed,
            },
            None => Range {
                start: Duration::ZERO,
                length: run.length(),
            },
        }
    }

    fn table(&self, run: &Run, cx: &Context<Self>) -> impl IntoElement + use<> {
        let range = self.range(run);
        let run_cost = run.cost_usd();

        let mut rows = vec![self.cost_row(run, range, cx)];
        let mut total = Numbers::default();
        for (ix, (step, step_run)) in
            run.workflow.steps.iter().zip(&run.steps).enumerate()
        {
            if self.selected_step.is_some_and(|selected| selected != ix) {
                continue;
            }
            let numbers = Numbers {
                time: step_run.elapsed,
                cost_usd: step_run.cost_usd(),
                tokens: step_run.calls.iter().map(|call| call.tokens).sum(),
            };
            total.cost_usd += numbers.cost_usd;
            total.tokens = total.tokens + numbers.tokens;

            rows.push(
                self.step_row(ix, step, step_run, &numbers, run_cost, range, cx),
            );
            if !self.collapsed_steps.contains(&ix) {
                rows.extend((0..step.agents.len()).map(|agent| {
                    self.agent_row(
                        ix,
                        agent,
                        &step.agents,
                        step_run,
                        run_cost,
                        range,
                        cx,
                    )
                }));
            }
        }
        total.time = self
            .selected_step
            .map_or(run.elapsed, |ix| run.steps[ix].elapsed);

        Table::new()
            .id("observatory")
            .xsmall()
            .min_w(MIN_WIDTH)
            .text_xs()
            .child(TableHeader::new().child(header_row(range)))
            .child(TableBody::new().children(rows))
            .child(
                TableFooter::new().child(
                    TableRow::new()
                        .font_semibold()
                        .child(label_cell().child("Total"))
                        .child(track_cell(range, cx))
                        .children(number_cells(&total, run_cost)),
                ),
            )
    }

    /// How the price grew in time.
    fn cost_row(&self, run: &Run, range: Range, cx: &Context<Self>) -> TableRow {
        let points: Vec<_> = (0..=COST_POINTS)
            .map(|ix| range.start + range.length * ix / COST_POINTS)
            .take_while(|time| *time <= run.elapsed)
            .map(|time| (time, run.cost_at(time)))
            .collect();
        let cost = run.cost_at(range.start + range.length);
        let color = cx.theme().chart_1;

        TableRow::new()
            .child(
                label_cell().child(
                    v_flex().child("Cost over time").child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child("cumulative"),
                    ),
                ),
            )
            .child(
                track_cell(range, cx).h(px(48.)).child(
                    div().absolute().inset_0().child(
                        AreaChart::new(points)
                            .id("cost-over-time")
                            .x(|(time, _)| seconds(*time))
                            .y(|(_, cost)| *cost)
                            .y_domain(0., run.cost_usd().max(0.01))
                            .point_count(COST_POINTS as usize + 1)
                            .name("Cost")
                            .tooltip_value(|_, _, cost| dollars(cost).into())
                            .stroke(color)
                            .fill(color.opacity(0.25))
                            .linear()
                            .x_axis(false)
                            .grid(false)
                            .appear(false),
                    ),
                ),
            )
            .child(number_cell(TIME_WIDTH))
            .child(number_cell(COST_WIDTH).child(dollars(cost)))
            .child(number_cell(SHARE_WIDTH))
            .child(number_cell(TOKENS_WIDTH))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    fn step_row(
        &self,
        ix: usize,
        step: &Step,
        run: &StepRun,
        numbers: &Numbers,
        run_cost: f64,
        range: Range,
        cx: &Context<Self>,
    ) -> TableRow {
        let has_agents = !step.agents.is_empty();
        let is_open = !self.collapsed_steps.contains(&ix);
        let muted = cx.theme().muted_foreground;
        // A step without agents has nothing below it, so its bar is a strong one.
        let color = if run.state == State::Failed {
            cx.theme().danger
        } else if has_agents {
            muted.opacity(0.4)
        } else {
            cx.theme().chart_1
        };

        TableRow::new()
            .child(
                label_cell().child(
                    h_flex()
                        .id(("step", ix))
                        .size_full()
                        .gap_1()
                        .child(
                            h_flex().size_4().flex_shrink_0().when(
                                has_agents,
                                |this| {
                                    this.child(Icon::new(chevron(is_open)).xsmall())
                                },
                            ),
                        )
                        .child(div().min_w_0().truncate().child(step.name.clone()))
                        .when(has_agents, |this| {
                            this.child(
                                div()
                                    .text_color(muted)
                                    .child(step.agents.len().to_string()),
                            )
                            .cursor_pointer()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.note("toggle agents of the step", ix, cx);
                                    if !this.collapsed_steps.remove(&ix) {
                                        this.collapsed_steps.insert(ix);
                                    }
                                    cx.notify();
                                },
                            ))
                        }),
                ),
            )
            .child(
                track_cell(range, cx).when(run.state != State::Waiting, |this| {
                    this.child(
                        range
                            .bar(run.start, run.end())
                            .top(px(9.))
                            .h(px(6.))
                            .rounded_full()
                            .bg(color),
                    )
                }),
            )
            .children(number_cells(numbers, run_cost))
    }

    /// The row of an agent, a click opens its detail.
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is another thing, a struct for them would be made only to be taken apart"
    )]
    fn agent_row(
        &self,
        step_ix: usize,
        agent_ix: usize,
        agents: &[Agent],
        run: &StepRun,
        run_cost: f64,
        range: Range,
        cx: &Context<Self>,
    ) -> TableRow {
        let agent = &agents[agent_ix];
        let color = agent_color(agent_ix, cx);
        let muted = cx.theme().muted_foreground;
        let own = || run.calls.iter().filter(|call| call.agent == agent_ix);
        let has_started = own().next().is_some();
        let numbers = Numbers {
            time: own().map(|call| call.elapsed).sum(),
            cost_usd: own().map(|call| call.cost_usd).sum(),
            tokens: own().map(|call| call.tokens).sum(),
        };
        let open = move |this: &mut Self,
                         _: &ClickEvent,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            this.open_agent(step_ix, agent_ix, window, cx);
        };

        TableRow::new()
            .when(has_started, |this| {
                this.hover(|this| this.bg(cx.theme().table_hover))
            })
            .child(
                label_cell().child(
                    h_flex()
                        .id(("agent", step_ix * 100 + agent_ix))
                        .size_full()
                        .pl_5()
                        .gap_2()
                        .child(
                            div().size_2().flex_shrink_0().rounded_full().bg(color),
                        )
                        .child(div().min_w_0().truncate().child(agent.name.clone()))
                        .child(div().text_color(muted).child(agent.effort.clone()))
                        .when(has_started, |this| {
                            this.cursor_pointer().on_click(cx.listener(open))
                        }),
                ),
            )
            .child(
                track_cell(range, cx).child(
                    div()
                        .id(("agent-track", step_ix * 100 + agent_ix))
                        .absolute()
                        .inset_0()
                        .children(
                            own().flat_map(|call| call_bar(call, range, color, cx)),
                        )
                        .when(has_started, |this| {
                            this.cursor_pointer().on_click(cx.listener(open))
                        }),
                ),
            )
            .text_color(muted)
            .children(number_cells(&numbers, run_cost))
    }
}

fn chevron(is_open: bool) -> IconName {
    if is_open {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    }
}

fn header_row(range: Range) -> TableRow {
    let head = |width: Pixels, text: &'static str| {
        TableHead::new()
            .w(width)
            .min_w(width)
            .flex_shrink_0()
            .text_right()
            .child(text)
    };

    TableRow::new()
        .child(
            TableHead::new()
                .w(LABEL_WIDTH)
                .flex_shrink_0()
                .child("Step / agent"),
        )
        .child(TableHead::new().relative().px_0().h(ROW_HEIGHT).children(
            range.ticks().into_iter().map(|tick| {
                div()
                    .absolute()
                    .left(relative(range.position(tick)))
                    .child(tick_label(tick))
            }),
        ))
        .child(head(TIME_WIDTH, "Time"))
        .child(head(COST_WIDTH, "Cost"))
        .child(head(SHARE_WIDTH, "%"))
        .child(head(TOKENS_WIDTH, "Tokens"))
}

fn tick_label(tick: Duration) -> String {
    match tick.as_secs() {
        0 => "0".to_string(),
        seconds if seconds % 60 == 0 => format!("{} min", seconds / 60),
        seconds => format!("{seconds} s"),
    }
}

fn label_cell() -> TableCell {
    TableCell::new().w(LABEL_WIDTH).flex_shrink_0().py_0()
}

/// A cell with the time axis and vertical lines below the labels.
fn track_cell(range: Range, cx: &App) -> TableCell {
    TableCell::new().relative().p_0().h(ROW_HEIGHT).children(
        range.ticks().into_iter().map(|tick| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(range.position(tick)))
                .w(px(1.))
                .bg(cx.theme().border.opacity(0.5))
        }),
    )
}

fn number_cell(width: Pixels) -> TableCell {
    TableCell::new()
        .w(width)
        .min_w(width)
        .flex_shrink_0()
        .py_0()
        .text_right()
        .whitespace_nowrap()
}

fn number_cells(numbers: &Numbers, run_cost: f64) -> [TableCell; 4] {
    let or_dash = |is_known: bool, text: String| {
        if is_known { text } else { "–".to_string() }
    };
    let has_cost = numbers.cost_usd > 0.;
    let share = 100. * numbers.cost_usd / run_cost.max(f64::MIN_POSITIVE);

    [
        (
            TIME_WIDTH,
            or_dash(!numbers.time.is_zero(), seconds(numbers.time)),
        ),
        (COST_WIDTH, or_dash(has_cost, dollars(numbers.cost_usd))),
        (SHARE_WIDTH, or_dash(has_cost, format!("{share:.0} %"))),
        (
            TOKENS_WIDTH,
            or_dash(numbers.tokens != Tokens::default(), tokens(numbers.tokens)),
        ),
    ]
    .map(|(width, text)| number_cell(width).child(text))
}
