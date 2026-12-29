//! The page Problems: errors in the code from the language servers, and below them the warnings,
//! errors and panics of the application from this run with the whole record of the journal.

use std::collections::HashSet;

use app_state::AppState;
use diagnostics::Problem;
use domain::{Diagnostic, Feature, Severity};
use gpui_kit::component::{
    ActiveTheme, Icon, Sizable, StyledExt, accordion::Accordion, h_flex, tag::Tag,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use ui::{code, message, row, section};

pub struct ProblemsView {
    state: Entity<AppState>,
    /// The indexes of the expanded problems from the start of the run.
    open: HashSet<usize>,
}

impl ProblemsView {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            open: HashSet::new(),
        }
    }

    fn problem(
        &self,
        ix: usize,
        problem: &Problem,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_open = self.open.contains(&ix);
        let view = cx.entity();
        let tag = match problem.level() {
            "WARN" => Tag::warning(),
            _ => Tag::danger(),
        };
        // The hours are enough of the whole time, all have the same date.
        let time = problem.time().get(11..19).unwrap_or_default().to_string();

        Accordion::new(("problem", ix))
            .small()
            .h_auto()
            .item(|item| {
                item.open(is_open)
                    .accessibility_label(problem.summary())
                    .title(
                        h_flex()
                            .w_full()
                            .gap_3()
                            .child(message(time, cx))
                            .child(
                                tag.outline()
                                    .small()
                                    .child(problem.level().to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_normal()
                                    .child(problem.summary()),
                            )
                            .when(problem.repeated > 0, |this| {
                                this.child(message(
                                    format!("+{}×", problem.repeated),
                                    cx,
                                ))
                            }),
                    )
                    .when(is_open, |item| {
                        item.child(code(
                            format!("problem-record-{ix}"),
                            "json",
                            &format!("{:#}", problem.record),
                        ))
                    })
            })
            .on_toggle_click(move |open, _, cx| {
                let is_open = !open.is_empty();
                view.update(cx, |this, cx| {
                    let state = this.state.read(cx);
                    state.note("toggle problem", format!("{ix}, {is_open}"));
                    if is_open {
                        this.open.insert(ix);
                    } else {
                        this.open.remove(&ix);
                    }
                    cx.notify();
                });
            })
    }
}

/// An error in the code, a click opens the file on its line.
fn code_problem(
    ix: usize,
    problem: &Diagnostic,
    state: &Entity<AppState>,
    cx: &App,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (icon, color) = match problem.severity {
        Severity::Error => (assets::IconName::CircleX, theme.danger),
        Severity::Warning => (assets::IconName::TriangleAlert, theme.warning),
        Severity::Info | Severity::Hint => (assets::IconName::Info, theme.info),
    };
    let place = format!("{}:{}:{}", problem.path, problem.line, problem.column);
    let (state, path, line) = (state.clone(), problem.path.clone(), problem.line);
    row(("code-problem", ix), cx)
        .test_support()
        .cursor_pointer()
        .hover(|this| this.bg(theme.muted))
        .child(Icon::new(icon).small().text_color(color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(problem.message.clone()),
        )
        .child(message(problem.source.clone(), cx))
        .child(message(place, cx))
        .on_click(move |_, _, cx| {
            state.update(cx, |state, cx| state.open_file_at(path.clone(), line, cx));
        })
}

impl Render for ProblemsView {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = self.state.read(cx);
        let has_code = state.offers(Feature::Diagnostics);
        let in_code = state.code_problems.items().iter().enumerate();
        let in_code: Vec<_> = in_code
            .map(|(ix, problem)| {
                code_problem(ix, problem, &self.state, cx).into_any_element()
            })
            .collect();
        let diagnostics = state.diagnostics();
        let problems = diagnostics.problems();
        let file = diagnostics.run_file().display().to_string();

        div().id("problems").size_full().overflow_y_scroll().child(
            v_flex()
                .w_full()
                .gap_2()
                .pb_4()
                .child(div().text_2xl().font_semibold().child("Problems"))
                .when(has_code, |this| {
                    this.child(section(
                        "In the code",
                        div(),
                        v_flex()
                            .gap_1()
                            .when(in_code.is_empty(), |this| {
                                this.child(message(
                                    "The language servers report nothing.",
                                    cx,
                                ))
                            })
                            .children(in_code),
                    ))
                })
                .child(
                    div()
                        .pt_2()
                        .text_lg()
                        .font_semibold()
                        .child("In the application"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(file),
                )
                .when(problems.is_empty(), |this| {
                    this.child(message("Nothing has gone wrong in this run.", cx))
                })
                // The newest is on top, but the index stays that from the start, so that what is
                // expanded does not jump.
                .children(
                    problems
                        .iter()
                        .enumerate()
                        .rev()
                        .map(|(ix, problem)| self.problem(ix, problem, cx)),
                ),
        )
    }
}
