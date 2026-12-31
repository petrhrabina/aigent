//! What Claude asks about and the answer of the user: a permission, questions with choices, or a plan. The
//! view belongs to one request, another one gets a view of its own, so an answer that is being written
//! cannot end at something else.

use crate::state::change;
use git::Patch;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable, StyledExt,
    button::Button,
    diff::{
        Diff, DiffChangeIndicator, DiffFile, DiffHunkSeparator, DiffMode, DiffState,
    },
    h_flex,
    input::{Input, InputEvent, InputState},
    questionnaire::{
        Questionnaire, QuestionnaireChoice, QuestionnaireChoiceDefinition,
        QuestionnaireChoices, QuestionnaireEvent, QuestionnaireInput,
        QuestionnaireInputDefinition, QuestionnaireItem,
        QuestionnaireItemDefinition, QuestionnaireShortcutMode, QuestionnaireState,
        QuestionnaireSubmission,
    },
    text::TextViewState,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, Pixels, Render, SharedString, StatefulInteractiveElement,
    StyleRefinement, Styled, TestSupportExt, Window, actions, assets, div, px,
};
use thread::{Decision, Permission, Question, Request, RequestKind, ThreadId};
use ui::{markdown, message};
use window::WindowState;

/// How high the text of a request can be, a longer one scrolls.
const HEIGHT: Pixels = px(240.);

/// The same for a plan, which is there to be read.
const PLAN_HEIGHT: Pixels = px(420.);

/// Where the keys of a request work: in the panel of a thread that has one.
pub(crate) const CONTEXT: &str = "ThreadRequest";

actions!(
    thread,
    [
        /// Yes to what Claude asks, this once. In questions it only goes to the choices.
        AllowRequest,
        /// Yes, and what the card lists is not asked about any more.
        AllowRequestAlways,
        /// No, with the reason when there is one.
        DenyRequest,
    ]
);

pub(crate) struct RequestView {
    state: Entity<WindowState>,
    thread: ThreadId,
    request: Request,
    /// How many others wait for their turn.
    others: usize,
    /// Why not, or what to do instead.
    reason: Entity<InputState>,
    body: Body,
}

/// What a kind of a request needs to be shown.
enum Body {
    /// With the diff of an edit and the number of its rows.
    Permission(Option<(Entity<DiffState>, usize)>),
    Questions(Entity<QuestionnaireState>),
    /// The parsed plan, when there is one.
    Plan(Option<Entity<TextViewState>>),
}

impl RequestView {
    pub(crate) fn new(
        state: Entity<WindowState>,
        thread: ThreadId,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hint = match request.kind {
            RequestKind::Permission(_) => "If not, why or what to do instead",
            RequestKind::Plan(_) => "If not, what to change in the plan",
            RequestKind::Questions(_) => "",
        };
        let reason = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        cx.subscribe(&reason, |this, reason, event: &InputEvent, cx| {
            // An empty one decides nothing.
            if matches!(event, InputEvent::PressEnter { .. })
                && !reason.read(cx).value().trim().is_empty()
            {
                this.deny(cx);
            }
        })
        .detach();
        let body = match &request.kind {
            RequestKind::Permission(asked) => {
                Body::Permission(asked.patch.as_ref().and_then(|it| diff(it, cx)))
            }
            RequestKind::Questions(questions) => {
                let form = form(questions, window, cx);
                cx.observe(&form, |_, _, cx| cx.notify()).detach();
                cx.subscribe(&form, |this, _, event: &QuestionnaireEvent, cx| {
                    if let QuestionnaireEvent::Submit(submission) = event {
                        this.submit(submission, cx);
                    }
                })
                .detach();
                Body::Questions(form)
            }
            RequestKind::Plan(plan) if plan.is_empty() => Body::Plan(None),
            RequestKind::Plan(plan) => {
                let plan = cx.new(|cx| TextViewState::markdown(plan, cx));
                cx.observe(&plan, |_, _, cx| cx.notify()).detach();
                Body::Plan(Some(plan))
            }
        };
        Self {
            state,
            thread,
            request,
            others: 0,
            reason,
            body,
        }
    }

    pub(crate) fn is_of(&self, thread: &ThreadId, request: &Request) -> bool {
        self.thread == *thread && self.request.id == request.id
    }

    pub(crate) fn set_others(&mut self, others: usize, cx: &mut Context<Self>) {
        if self.others != others {
            self.others = others;
            cx.notify();
        }
    }

    /// Whether the cursor is in it, so that it has to go elsewhere when the request is gone.
    pub(crate) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        match &self.body {
            Body::Questions(form) => {
                form.read(cx).focus_handle().contains_focused(window, cx)
            }
            _ => self.reason.focus_handle(cx).is_focused(window),
        }
    }

    fn answer(&self, decision: Decision, cx: &mut App) {
        let (thread, request) = (self.thread.clone(), self.request.id.clone());
        change(&self.state, cx, |it, cx| {
            it.answer(thread, request, decision, cx);
        });
    }

    /// `is_by_key` is refused for what must not be allowed by a single key.
    pub(crate) fn allow(
        &self,
        is_by_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (&self.request.kind, &self.body) {
            (RequestKind::Permission(asked), _) if asked.needs_care && is_by_key => {
            }
            (_, Body::Questions(form)) => {
                form.update(cx, |form, cx| form.focus_current_item(window, cx));
            }
            _ => self.answer(Decision::Allow, cx),
        }
    }

    pub(crate) fn allow_always(&self, is_by_key: bool, cx: &mut Context<Self>) {
        if let RequestKind::Permission(asked) = &self.request.kind
            && !asked.grants.is_empty()
            && !(asked.needs_care && is_by_key)
        {
            self.answer(Decision::AllowAlways, cx);
        }
    }

    pub(crate) fn deny(&self, cx: &mut Context<Self>) {
        let reason = self.reason.read(cx).value().trim().to_string();
        self.answer(Decision::Deny(reason), cx);
    }

    fn submit(&self, submission: &QuestionnaireSubmission, cx: &mut Context<Self>) {
        let RequestKind::Questions(questions) = &self.request.kind else {
            return;
        };
        let answers = questions.iter().enumerate().map(|(ix, question)| {
            let Some(answer) = submission.answer(&ix.to_string()) else {
                return Vec::new();
            };
            let label = |choice: &SharedString| {
                let ix: usize = choice.parse().ok()?;
                Some(question.choices.get(ix)?.label.clone())
            };
            let chosen = answer.choices().iter().filter_map(label);
            let own = answer.freeform().map(|it| it.trim().to_string());
            chosen.chain(own).collect()
        });
        self.answer(Decision::Answers(answers.collect()), cx);
    }

    // The parts

    /// What is asked, who asks and how many others wait.
    fn title(&self, title: String, cx: &Context<Self>) -> impl IntoElement + use<> {
        let others = match self.others {
            0 => None,
            1 => Some("1 more waits".to_string()),
            count => Some(format!("{count} more wait")),
        };
        let asker = self.request.asker.as_ref();
        v_flex()
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(div().text_sm().font_medium().child(title))
                    .children(others.map(|text| {
                        div()
                            .id("other-requests")
                            .test_support()
                            .flex_shrink_0()
                            .child(message(text, cx))
                    })),
            )
            .children(asker.map(|task| message(format!("Subagent: {task}"), cx)))
    }

    fn permission(
        &self,
        asked: &Permission,
        diff: Option<&(Entity<DiffState>, usize)>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let id = SharedString::from(format!("request-{}", self.request.id));
        let input = match (diff, &asked.patch) {
            (Some((diff, rows)), Some(patch)) => {
                let file = patch.files.first().map(|it| it.path.clone());
                // The library draws only the rows in sight, so it has to know its height.
                #[expect(
                    clippy::cast_precision_loss,
                    reason = "an edit that is asked about has no more than hundreds of rows"
                )]
                let height = theme.mono_font_size * 1.6 * (*rows as f32);
                let diff = Diff::new(diff)
                    // The library would multiply it by the size of the letters of the window.
                    .text_size(theme.mono_font_size)
                    .line_number(true)
                    .syntax_highlight(true)
                    .header_visible(false)
                    .hunk_separator(DiffHunkSeparator::Simple)
                    .change_indicator(DiffChangeIndicator::Bars)
                    .size_full();
                v_flex()
                    .id(id)
                    .test_support()
                    .gap_1()
                    .text_sm()
                    .font_family(theme.mono_font_family.clone())
                    .children(file)
                    .child(
                        div()
                            .id("request-diff")
                            .test_support()
                            .w_full()
                            .h(height.min(HEIGHT))
                            .child(diff),
                    )
            }
            _ => div()
                .id(id)
                .test_support()
                .max_h(HEIGHT)
                .overflow_y_scroll()
                .text_sm()
                .font_family(theme.mono_font_family.clone())
                .child(asked.input.clone()),
        };
        v_flex()
            .gap_1()
            .child(self.title(format!("Allow {}?", asked.tool), cx))
            .children(asked.purpose.clone().map(|it| message(it, cx)))
            // All of it can be read before the answer, however long it is.
            .child(input)
            .children(asked.warnings.iter().map(|text| {
                h_flex()
                    .items_start()
                    .gap_2()
                    .text_sm()
                    .text_color(theme.warning)
                    .child(
                        Icon::new(assets::IconName::TriangleAlert).xsmall().mt_1(),
                    )
                    .child(div().min_w_0().child(text.clone()))
            }))
            .child(message(
                format!("Working directory: {}", asked.cwd.display()),
                cx,
            ))
            .when(!asked.grants.is_empty(), |this| {
                this.child(
                    v_flex()
                        .id("request-grants")
                        .test_support()
                        .child(message("“Always” allows from now on:", cx))
                        .max_h(HEIGHT)
                        .overflow_y_scroll()
                        .children(asked.grants.iter().map(|grant| {
                            div()
                                .pl_3()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(format!("• {} ({})", grant.what, grant.place))
                        })),
                )
            })
    }

    fn plan(
        &self,
        plan: Option<&Entity<TextViewState>>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let text = match plan {
            Some(plan) => markdown(plan).into_any_element(),
            None => message(
                "Claude has written no plan down. It wants to end the planning and begin to work.",
                cx,
            ),
        };
        v_flex()
            .gap_1()
            .child(self.title("Is this plan good?".to_string(), cx))
            .child(
                div()
                    .id("request-plan")
                    .test_support()
                    .max_h(PLAN_HEIGHT)
                    .overflow_y_scroll()
                    .text_sm()
                    .child(text),
            )
    }

    fn questions(
        &self,
        questions: &[Question],
        form: &Entity<QuestionnaireState>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let progress = form.read(cx).progress();
        let title = match progress.total() {
            1 => "Claude asks".to_string(),
            total => format!("Claude asks, {} of {total}", progress.current()),
        };
        let theme = cx.theme();
        let items = questions.iter().enumerate().map(|(ix, question)| {
            let name = SharedString::from(ix.to_string());
            let choices = question.choices.iter().enumerate();
            let choices = choices.map(|(ix, choice)| {
                let label = div().text_sm().child(choice.label.clone());
                let preview = choice.preview.clone().map(|preview| {
                    div()
                        .p_2()
                        .rounded(theme.radius)
                        .bg(theme.background)
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .child(preview)
                });
                QuestionnaireChoice::new(form, name.clone(), ix.to_string())
                    // That of a field is hardly seen on the card.
                    .indicator_style(
                        StyleRefinement::default()
                            .border_color(theme.muted_foreground),
                    )
                    .child(label)
                    .child(message(choice.description.clone(), cx))
                    .children(preview)
            });
            QuestionnaireItem::new(form, name.clone())
                .child(
                    v_flex()
                        .when(!question.header.is_empty(), |this| {
                            this.child(message(question.header.clone(), cx))
                        })
                        .child(div().text_sm().child(question.text.clone()))
                        .when(question.is_multiple, |this| {
                            this.child(message("More of them can be chosen", cx))
                        }),
                )
                .child(
                    QuestionnaireChoices::new(form, name.clone()).children(choices),
                )
                .child(QuestionnaireInput::new(form, name))
        });
        v_flex().gap_2().child(self.title(title, cx)).child(
            div()
                .id("request-questions")
                .test_support()
                .max_h(PLAN_HEIGHT)
                .overflow_y_scroll()
                .child(Questionnaire::new(form).small().children(items)),
        )
    }

    fn question_buttons(
        form: &Entity<QuestionnaireState>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        type Step = fn(
            &mut QuestionnaireState,
            &mut Window,
            &mut Context<QuestionnaireState>,
        ) -> bool;
        let navigation = form.read(cx).navigation_state();
        let button = |id, label, does, step: Step| {
            let form = form.clone();
            Button::new(id)
                .small()
                .outline()
                .label(label)
                .tooltip(does)
                .on_click(move |_, window, cx| {
                    form.update(cx, |form, cx| step(form, window, cx));
                })
        };
        h_flex()
            .justify_end()
            .gap_2()
            .when(navigation.is_previous_visible(), |this| {
                this.child(button(
                    "previous-question",
                    "Back",
                    "Go back to the question before",
                    QuestionnaireState::go_previous,
                ))
            })
            .when(navigation.is_skip_visible(), |this| {
                this.child(button(
                    "skip-question",
                    "Skip",
                    "Leave this question without an answer",
                    QuestionnaireState::skip_current,
                ))
            })
            .when(navigation.is_next_visible(), |this| {
                this.child(
                    button(
                        "next-question",
                        "Next",
                        "Go to the next question (⌘⏎)",
                        QuestionnaireState::go_next,
                    )
                    .disabled(!navigation.is_confirmable()),
                )
            })
            .when(navigation.is_submit_visible(), |this| {
                this.child(
                    button(
                        "send-answers",
                        "Answer",
                        "Send the answers to Claude (⌘⏎)",
                        QuestionnaireState::submit,
                    )
                    .disabled(!navigation.is_confirmable()),
                )
            })
            .child(Self::no(
                "Don't answer",
                "Claude goes on without an answer",
                cx,
            ))
    }

    fn no(label: &'static str, does: &str, cx: &Context<Self>) -> Button {
        Button::new("reject")
            .small()
            .outline()
            .icon(Icon::new(IconName::Close).text_color(cx.theme().danger))
            .label(label)
            .tooltip(format!("{does} (⌥⌘Y)"))
            .on_click(cx.listener(|this, _, _, cx| this.deny(cx)))
    }

    /// The reason and the buttons of a yes and a no.
    fn yes_or_no(
        &self,
        yes: &'static str,
        has_key: bool,
        has_always: bool,
        no: &str,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let with_key = |does: &str, key: &str| {
            if has_key {
                format!("{does} ({key})")
            } else {
                does.to_string()
            }
        };
        v_flex()
            .gap_2()
            .child(Input::new(&self.reason).small().aria_label("Reason"))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("allow")
                            .small()
                            .outline()
                            .icon(
                                Icon::new(IconName::Check)
                                    .text_color(cx.theme().success),
                            )
                            .label("Yes")
                            .tooltip(with_key(yes, "⌘Y"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.allow(false, window, cx);
                            })),
                    )
                    .when(has_always, |this| {
                        let does =
                            "Allow it, and do not ask about what is listed above";
                        this.child(
                            Button::new("allow-always")
                                .small()
                                .outline()
                                .label("Always")
                                .tooltip(with_key(does, "⇧⌘Y"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.allow_always(false, cx);
                                })),
                        )
                    })
                    .child(Self::no("No", no, cx))
                    .child(
                        Button::new("cancel-turn")
                            .small()
                            .outline()
                            .label("Cancel")
                            .tooltip("Do not allow it and stop Claude (Escape)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let thread = this.thread.clone();
                                change(&this.state, cx, |it, cx| {
                                    it.stop(thread, cx);
                                });
                            })),
                    ),
            )
    }
}

impl Render for RequestView {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (content, buttons) = match (&self.request.kind, &self.body) {
            (RequestKind::Questions(questions), Body::Questions(form)) => (
                self.questions(questions, form, cx).into_any_element(),
                Self::question_buttons(form, cx).into_any_element(),
            ),
            (RequestKind::Permission(asked), Body::Permission(diff)) => (
                self.permission(asked, diff.as_ref(), cx).into_any_element(),
                self.yes_or_no(
                    "Allow it this once",
                    !asked.needs_care,
                    !asked.grants.is_empty(),
                    "Do not allow it, Claude goes on without it",
                    cx,
                )
                .into_any_element(),
            ),
            (_, body) => {
                let plan = match body {
                    Body::Plan(plan) => plan.as_ref(),
                    _ => None,
                };
                let buttons = self.yes_or_no(
                    "End the planning and work by the plan",
                    true,
                    false,
                    "Claude goes on with the planning",
                    cx,
                );
                (
                    self.plan(plan, cx).into_any_element(),
                    buttons.into_any_element(),
                )
            }
        };
        crate::composer::card(cx)
            .min_h_24()
            .child(
                div()
                    .id("request-content")
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_3()
                    .py_2()
                    .child(content),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .p_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(buttons),
            )
    }
}

/// The patch in one column. `None` when the library does not understand it, then the words of Claude are
/// there.
fn diff(
    patch: &Patch,
    cx: &mut Context<RequestView>,
) -> Option<(Entity<DiffState>, usize)> {
    let files = match DiffFile::parse(&patch.text) {
        Ok(files) => files,
        Err(error) => {
            let (line, reason) = (error.line(), error.message().to_string());
            tracing::error!(
                line,
                reason,
                "the patch of a question cannot be parsed"
            );
            return None;
        }
    };
    // From the first hunk on, each has a header, which is a row too.
    let rows = patch
        .text
        .lines()
        .skip_while(|line| !line.starts_with("@@"));
    let rows = rows.count();
    let diff = cx.new(|cx| DiffState::new(files, cx).with_mode(DiffMode::Unified));
    Some((diff, rows))
}

/// The form of the kit. The questions and the choices go by their order, their texts can repeat.
fn form(
    questions: &[Question],
    window: &mut Window,
    cx: &mut Context<RequestView>,
) -> Entity<QuestionnaireState> {
    let items = questions.iter().enumerate().map(|(ix, question)| {
        let choices = question.choices.iter().enumerate().map(|(ix, choice)| {
            QuestionnaireChoiceDefinition::new(ix.to_string(), choice.label.clone())
                .with_description(choice.description.clone())
        });
        let own = cx.new(|cx| {
            InputState::new(window, cx).placeholder("An answer of your own")
        });
        let own = QuestionnaireInputDefinition::new(own, "An answer of your own");
        QuestionnaireItemDefinition::new(ix.to_string(), question.text.clone())
            .with_multiple(question.is_multiple)
            .with_choices(choices)
            .with_input(own)
    });
    let items = items.collect();
    cx.new(|cx| {
        QuestionnaireState::new(items, cx)
            .expect("names by the order do not repeat")
            .with_shortcuts(QuestionnaireShortcutMode::Numbers)
    })
}
