//! The graph of the dependencies of steps. The kit has no graph, so the layout and the lines are
//! our own.

use std::rc::Rc;

use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable, h_flex, spinner::Spinner, v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, Div, InteractiveElement, IntoElement, ParentElement, Path,
    PathBuilder, Pixels, Point, Rems, Stateful, StatefulInteractiveElement, Styled,
    TestSupportExt, Window, assets, canvas, div, point, px, rems,
};
use ui::{dollars, seconds};
use workflow::{Run, State, Workflow};

/// The sizes are in these, so that the graph grows with the letters.
const UNITS_IN_REM: f32 = 16.;

const NODE_WIDTH: f32 = 188.;
const NODE_HEIGHT: f32 = 44.;
const GAP_X: f32 = 32.;
const GAP_Y: f32 = 12.;
/// The radius of the rounded lines.
const CORNER: f32 = 6.;

/// The upper left corner of each step, in the same order as `Workflow::steps`.
///
/// The longest way through the dependencies gives the column. In a column a step tries to be at the
/// height of the steps it waits for, so that the lines are as straight as they can be.
fn layout(workflow: &Workflow) -> Vec<(f32, f32)> {
    const ROW: f32 = NODE_HEIGHT + GAP_Y;
    let steps = &workflow.steps;
    let needs: Vec<Vec<usize>> = steps
        .iter()
        .map(|step| {
            (0..steps.len())
                .filter(|&ix| step.needs.contains(&steps[ix].name))
                .collect()
        })
        .collect();

    // The steps are written so that the dependencies are always before them.
    let mut columns = vec![0; steps.len()];
    for ix in 0..steps.len() {
        columns[ix] = needs[ix]
            .iter()
            .map(|&needed| columns[needed] + 1)
            .max()
            .unwrap_or(0);
    }

    let mut tops = vec![0.0; steps.len()];
    for column in 0..=columns.iter().copied().max().unwrap_or(0) {
        let members: Vec<_> = (0..steps.len())
            .filter(|&ix| columns[ix] == column)
            .collect();
        let wanted: Vec<f32> = members
            .iter()
            .map(|&ix| {
                let count = number(needs[ix].len().max(1));
                needs[ix].iter().map(|&needed| tops[needed]).sum::<f32>() / count
            })
            .collect();

        let mut placed: Vec<f32> = Vec::new();
        for &top in &wanted {
            placed.push(placed.last().map_or(top, |above| top.max(above + ROW)));
        }
        // The shift downwards is evened out, so that the column lies around the wanted height.
        let shift = (placed.iter().sum::<f32>() - wanted.iter().sum::<f32>())
            / number(members.len().max(1));
        for (&ix, top) in members.iter().zip(placed) {
            tops[ix] = top - shift;
        }
    }

    let highest = tops.iter().copied().fold(f32::INFINITY, f32::min);
    columns
        .into_iter()
        .zip(tops)
        .map(|(column, top)| (number(column) * (NODE_WIDTH + GAP_X), top - highest))
        .collect()
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a workflow has some tens of steps"
)]
fn number(steps: usize) -> f32 {
    steps as f32
}

/// A bent line with rounded corners, it turns right before its target. The `unit` is what the sizes
/// here are in.
fn edge(from: Point<Pixels>, to: Point<Pixels>, unit: Pixels) -> Option<Path> {
    let mut path = PathBuilder::stroke(px(1.5));
    path.move_to(from);

    let turn = to.x - unit * (GAP_X / 2.);
    let height = to.y - from.y;
    if height.abs() < px(1.) {
        path.line_to(to);
    } else {
        let corner = (unit * CORNER).min(height.abs() / 2.);
        let down = if height > px(0.) { corner } else { -corner };
        path.line_to(point(turn - corner, from.y));
        path.curve_to(point(turn, from.y + down), point(turn, from.y));
        path.line_to(point(turn, to.y - down));
        path.curve_to(point(turn + corner, to.y), point(turn, to.y));
        path.line_to(to);
    }
    path.build()
        .inspect_err(
            |error| tracing::error!(%error, "an edge of the graph cannot be drawn"),
        )
        .ok()
}

fn units(count: f32) -> Rems {
    rems(count / UNITS_IN_REM)
}

/// What the graph is of.
#[derive(Clone, Copy)]
pub(crate) struct Graph<'a> {
    pub(crate) workflow: &'a Workflow,
    /// A run of the same steps.
    pub(crate) run: Option<&'a Run>,
    pub(crate) selected: Option<usize>,
}

type OnClick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// `on_click` gets the index of the step.
pub(crate) fn graph(
    of: Graph,
    on_click: impl Fn(usize, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let on_click: OnClick = Rc::new(on_click);
    let Graph { workflow, run, .. } = of;
    let tops = layout(workflow);
    let width = tops.iter().map(|(x, _)| *x).fold(0., f32::max) + NODE_WIDTH;
    let height = tops.iter().map(|(_, y)| *y).fold(0., f32::max) + NODE_HEIGHT;

    let is_done =
        |ix: usize| run.is_some_and(|run| run.steps[ix].state == State::Done);
    let mut edges = Vec::new();
    for (to, step) in workflow.steps.iter().enumerate() {
        for (from, needed) in workflow.steps.iter().enumerate() {
            if step.needs.contains(&needed.name) {
                edges.push((tops[from], tops[to], is_done(from)));
            }
        }
    }
    // The finished lines come on top.
    edges.sort_by_key(|(_, _, done)| *done);
    let (done_color, color) = (
        // Opaque, so that lines over each other do not get lighter.
        cx.theme().background.blend(cx.theme().success.opacity(0.6)),
        cx.theme().border,
    );

    let lines = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let unit = window.rem_size() / UNITS_IN_REM;
            let at = |x: f32, y: f32| {
                bounds.origin + point(unit * x, unit * (y + NODE_HEIGHT / 2.))
            };
            for (from, to, done) in &edges {
                if let Some(path) =
                    edge(at(from.0 + NODE_WIDTH, from.1), at(to.0, to.1), unit)
                {
                    window.paint_path(path, if *done { done_color } else { color });
                }
            }
        },
    )
    .absolute()
    .size_full();

    div()
        .w_full()
        .child(
            div().w_full().pb_4().overflow_x_scrollbar().child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .w(units(width))
                    .h(units(height))
                    .child(lines)
                    .children(tops.into_iter().enumerate().map(|(ix, (x, y))| {
                        node(of, ix, on_click.clone(), cx)
                            .left(units(x))
                            .top(units(y))
                            .test_support()
                    })),
            ),
        )
        .into_any_element()
}

fn node(of: Graph, ix: usize, on_click: OnClick, cx: &App) -> Stateful<Div> {
    let Graph {
        workflow,
        run,
        selected,
    } = of;
    let step = &workflow.steps[ix];
    let step_run = run.map(|run| &run.steps[ix]);
    let state = step_run.map_or(State::Waiting, |run| run.state);
    let is_selected = selected == Some(ix);
    let muted = cx.theme().muted_foreground;

    let detail = match step_run {
        // What it is made of.
        None => step.description.clone(),
        Some(run) if run.state == State::Waiting => "Waiting".to_string(),
        Some(run) if step.agents.is_empty() => seconds(run.elapsed),
        Some(run) => {
            format!("{} · {}", seconds(run.elapsed), dollars(run.cost_usd()))
        }
    };

    h_flex()
        .id(("node", ix))
        .absolute()
        .w(units(NODE_WIDTH))
        .h(units(NODE_HEIGHT))
        .gap_2()
        .px_2()
        .rounded_full()
        .border_1()
        .border_color(if is_selected {
            cx.theme().primary
        } else if state == State::Failed {
            cx.theme().danger
        } else {
            cx.theme().border
        })
        .bg(cx.theme().secondary)
        .cursor_pointer()
        .hover(|this| this.bg(cx.theme().secondary_hover))
        .on_click(move |_, window, cx| on_click(ix, window, cx))
        .child(
            h_flex().size_6().flex_shrink_0().justify_center().map(
                |this| match state {
                    State::Waiting => this.child(
                        Icon::new(assets::IconName::CircleDashed)
                            .small()
                            .text_color(muted),
                    ),
                    State::Running => this.child(Spinner::new().small()),
                    State::Done => this.child(
                        Icon::new(IconName::CircleCheck)
                            .small()
                            .text_color(cx.theme().success),
                    ),
                    State::Failed => this.child(
                        Icon::new(IconName::CircleX)
                            .small()
                            .text_color(cx.theme().danger),
                    ),
                    State::Cancelled => this.child(
                        Icon::new(IconName::CircleX)
                            .small()
                            .text_color(cx.theme().warning),
                    ),
                },
            ),
        )
        .child(
            v_flex()
                .min_w_0()
                .child(
                    div()
                        .text_sm()
                        .line_height(units(18.))
                        .truncate()
                        .child(step.name.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .line_height(units(14.))
                        .truncate()
                        .text_color(muted)
                        .child(detail),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::{GAP_Y, NODE_HEIGHT, layout};
    use workflow::{Step, Workflow, WorkflowId};

    #[test]
    fn steps_never_overlap_and_needed_ones_are_on_the_left() {
        let step = |name: &str, needs: &[&str]| Step {
            name: name.into(),
            description: String::new(),
            needs: needs.iter().map(ToString::to_string).collect(),
            agents: Vec::new(),
        };
        let workflow = Workflow {
            id: WorkflowId::new("test"),
            name: "Test".into(),
            description: String::new(),
            result: String::new(),
            project: None,
            input: None,
            steps: vec![
                step("start", &[]),
                step("statics", &["start"]),
                step("a", &["start"]),
                step("b", &["start"]),
                step("c", &["start"]),
                step("judge", &["statics"]),
                step("gate", &["a", "b", "c", "judge"]),
                step("report", &["gate"]),
            ],
        };

        let places = layout(&workflow);
        for (ix, (x, y)) in places.iter().enumerate() {
            for (other, (other_x, other_y)) in places.iter().enumerate() {
                if ix != other && (x - other_x).abs() < 0.1 {
                    assert!((y - other_y).abs() >= NODE_HEIGHT + GAP_Y - 0.1);
                }
                let step = &workflow.steps[ix];
                if step.needs.contains(&workflow.steps[other].name) {
                    assert!(other_x < x, "{}", step.name);
                }
            }
        }
        // A line from a step straight to one that waits only for it is straight.
        assert_eq!(places[1].1, places[5].1);
    }
}
