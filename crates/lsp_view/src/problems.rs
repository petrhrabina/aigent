//! The page Problems: errors in the code from the language servers, and below them the warnings,
//! errors and panics of the application from this run with the whole record of the journal.

use std::collections::HashSet;

use diagnostics::Problem;
use gpui_kit::component::{
    ActiveTheme, Sizable, StyledExt, accordion::Accordion, h_flex, tag::Tag, v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    Render, StatefulInteractiveElement, Styled, Window, div, relative,
};
use ui::{code, message};
use window::WindowState;

use crate::code_list::CodeList;

/// The page.
pub struct ProblemsView {
    state: Entity<WindowState>,
    /// `None` when the window has no language servers.
    code: Option<Entity<CodeList>>,
    /// The indexes of the expanded problems from the start of the run.
    open: HashSet<usize>,
}

impl ProblemsView {
    /// Over the problems of the state and of the journal of this run.
    pub fn new(
        state: Entity<WindowState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let servers = state.read(cx).servers().cloned();
        Self {
            code: servers.map(|servers| {
                cx.new(|cx| CodeList::new(state.clone(), servers, window, cx))
            }),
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

impl Render for ProblemsView {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = self.state.read(cx);
        let code = self.code.clone().filter(|_| state.offers_servers());
        let has_code = code.is_some();
        let diagnostics = state.diagnostics();
        let problems = diagnostics.problems();
        let file = diagnostics.run_file().display().to_string();
        let is_code_empty = code.as_ref().is_none_or(|it| it.read(cx).is_empty(cx));

        let of_app = v_flex()
            .w_full()
            .gap_2()
            .pb_4()
            .child(div().text_lg().font_semibold().child("In the application"))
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
            );
        // Each part scrolls by itself: the list of the code draws only the rows in sight, for which it
        // has to know its height.
        v_flex()
            .id("problems")
            .size_full()
            .gap_4()
            .child(div().text_2xl().font_semibold().child("Problems"))
            .when_some(code, |this, code| {
                let code = div().w_full().child(code);
                this.child(if is_code_empty {
                    code.flex_shrink_0()
                } else {
                    code.flex_1().min_h_0()
                })
            })
            .child(
                div()
                    .id("problems-of-app")
                    .w_full()
                    .overflow_y_scroll()
                    .map(|this| {
                        if is_code_empty || !has_code {
                            this.flex_1().min_h_0()
                        } else {
                            // What there is to say is mostly short.
                            this.flex_shrink_0().max_h(relative(0.4))
                        }
                    })
                    .child(of_app),
            )
    }
}
