//! The first page of a workspace: counts and the last activity.

use std::cmp::Reverse;
use std::time::SystemTime;

use app_state::{AppState, Loadable, Slot};
use domain::{State, ThreadStatus};
use gpui_kit::component::{ActiveTheme, Icon, Sizable, StyledExt, h_flex, v_flex};
use gpui_kit::*;
use ui::{ago, failed, loading, message, section, thread_icon};

/// How many of the last events are shown.
const RECENT: usize = 8;

pub struct Overview {
    state: Entity<AppState>,
}

type Open = Box<dyn Fn(&mut AppState, &mut Context<AppState>)>;

/// A row of the activity, a click opens the thread or the run.
struct Activity {
    time: SystemTime,
    title: String,
    detail: String,
    icon: AnyElement,
    open: Open,
}

impl Overview {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }

    fn cards(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let state = self.state.read(cx);
        let projects = count(&state.projects, |project| !project.archived);
        let waiting = count(&state.threads, |thread| {
            !thread.archived && thread.status == ThreadStatus::Waiting
        });
        let working = count(&state.threads, |thread| {
            !thread.archived && thread.status == ThreadStatus::Working
        });
        let failed_runs = count(&state.runs, |run| {
            !run.archived && run.state == State::Failed
        });
        let running = if state.running_run().is_some() {
            "a workflow is running"
        } else {
            "no workflow is running"
        };

        h_flex()
            .w_full()
            // Next to the panel of a thread the label wraps, the cards stay equally high even so.
            .items_stretch()
            .gap_3()
            .child(card("Projects", projects, "active", cx))
            .child(card("Waiting for you", waiting, "threads", cx))
            .child(card("Working", working, "threads", cx))
            .child(card("Failed runs", failed_runs, running, cx))
    }

    fn activity(&self, cx: &Context<Self>) -> AnyElement {
        let state = self.state.read(cx);
        for (slot, error) in [
            (Slot::Threads, state.threads.error()),
            (Slot::Runs, state.runs.error()),
        ] {
            if let Some(error) = error {
                let state = self.state.clone();
                return failed("retry-activity", error, move |_, _, cx| {
                    state.update(cx, |state, cx| state.retry(slot, cx));
                });
            }
        }
        if state.threads.ready().is_none() || state.runs.ready().is_none() {
            return loading(cx);
        }

        let threads = state.threads.items().iter().filter(|it| !it.archived);
        let threads = threads.map(|thread| {
            let id = thread.id.clone();
            Activity {
                time: thread.modified,
                title: thread.title.clone(),
                detail: "Thread".into(),
                icon: thread_icon(thread.status, cx).small().into_any_element(),
                open: Box::new(move |state, cx| state.open_thread(id.clone(), cx)),
            }
        });
        let runs = state.runs.items().iter().map(|run| {
            let id = run.id.clone();
            let project = state.find_project(&run.project);
            Activity {
                time: run.started + run.elapsed,
                title: run.workflow.name.clone(),
                detail: project
                    .map_or_else(String::new, |project| project.name.clone()),
                icon: Icon::new(assets::IconName::Workflow)
                    .small()
                    .into_any_element(),
                open: Box::new(move |state, cx| state.open_run(id.clone(), cx)),
            }
        });
        let mut activity: Vec<_> = threads.chain(runs).collect();
        activity.sort_by_key(|item| Reverse(item.time));
        if activity.is_empty() {
            return message("Nothing has happened here yet.", cx);
        }

        let rows = activity.into_iter().take(RECENT).enumerate();
        v_flex()
            .w_full()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(cx.theme().border)
            .children(rows.map(|(ix, item)| {
                let state = self.state.clone();
                h_flex()
                    .id(("activity", ix))
                    .gap_3()
                    .px_4()
                    .py_2()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|this| this.bg(cx.theme().muted))
                    .child(item.icon)
                    .child(div().flex_1().min_w_0().truncate().child(item.title))
                    .child(message(item.detail, cx))
                    .child(message(ago(item.time), cx))
                    .on_click(move |_, _, cx| {
                        state.update(cx, |state, cx| (item.open)(state, cx))
                    })
            }))
            .into_any_element()
    }
}

/// The number of items that meet the condition. A dash means there are no data.
fn count<T>(items: &Loadable<Vec<T>>, is_counted: impl Fn(&T) -> bool) -> String {
    items.ready().map_or_else(
        || "–".to_string(),
        |items| {
            items
                .iter()
                .filter(|item| is_counted(item))
                .count()
                .to_string()
        },
    )
}

/// A card with one number.
fn card(
    label: &'static str,
    value: String,
    detail: &'static str,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .min_w_0()
        .flex_1()
        .gap_1()
        .p_4()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(cx.theme().border)
        .child(message(label, cx))
        .child(div().text_2xl().font_semibold().child(value))
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(detail),
        )
}

impl Render for Overview {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let state = self.state.read(cx);
        let page = div().id("overview").size_full().overflow_y_scroll();
        let retry = |slot: Slot| {
            let state = self.state.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                state.update(cx, |state, cx| state.retry(slot, cx));
            }
        };

        let Some(workspace) = &state.workspace else {
            return page.child(match &state.workspaces {
                Loadable::Failed(error) => {
                    failed("retry-workspaces", error, retry(Slot::Workspaces))
                }
                Loadable::Loading => loading(cx),
                Loadable::Ready(_) => message("There is no workspace.", cx),
            });
        };
        page.child(
            v_flex()
                .w_full()
                .gap_4()
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_2xl()
                                .font_semibold()
                                .child(workspace.name.clone()),
                        )
                        .child(message(workspace.cwd.display().to_string(), cx)),
                )
                .children(state.projects.error().map(|error| {
                    failed("retry-projects", error, retry(Slot::Projects))
                }))
                .child(self.cards(cx))
                .child(section("Recent activity", div(), self.activity(cx))),
        )
    }
}
