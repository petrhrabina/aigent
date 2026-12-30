//! The first page of a workspace: counts, the worktrees in no project and the last activity, of what the
//! backend offers. Without
//! a workspace it leads to the first one.

use std::cmp::Reverse;
use std::time::SystemTime;

use app_state::{AppState, Panel, Slot};
use domain::{BackendError, Feature, State, ThreadStatus, Workspace};
use gpui_kit::component::{
    ActiveTheme, Icon, IconName, Sizable, StyledExt,
    alert::Alert,
    button::{Button, ButtonVariants},
    empty::{
        Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia,
        EmptyMediaVariant, EmptyTitle,
    },
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, Styled, Window, assets, div,
};
use loadable::Loadable;
use project_view::worktree_row;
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
            .when(state.offers(Feature::Projects), |this| {
                this.child(card("Projects", projects, "active", cx))
            })
            .when(state.offers(Feature::Threads), |this| {
                this.child(card("Waiting for you", waiting, "threads", cx))
                    .child(card("Working", working, "threads", cx))
            })
            .when(state.offers(Feature::Workflows), |this| {
                this.child(card("Failed runs", failed_runs, running, cx))
            })
    }

    /// The name, the folder and the state of git.
    fn header(
        &self,
        workspace: &Workspace,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let state = self.state.read(cx);
        let git = state.git_status(cx).filter(|_| state.offers_changes());
        let git = git.map(|git| {
            let changes = match git.changes.len() {
                0 => String::new(),
                1 => "  ·  1 changed file".to_string(),
                count => format!("  ·  {count} changed files"),
            };
            h_flex()
                .gap_1()
                .text_color(cx.theme().muted_foreground)
                .child(Icon::new(assets::IconName::GitBranch).xsmall())
                .child(message(format!("{}{changes}", git.branch_name()), cx))
        });
        v_flex()
            .gap_1()
            .child(
                div()
                    .text_2xl()
                    .font_semibold()
                    .child(workspace.name.clone()),
            )
            .child(message(workspace.cwd.display().to_string(), cx))
            .children(git)
    }

    /// The folder is gone, so there is nothing to work over until it is back.
    fn missing(&self, workspace: &Workspace) -> impl IntoElement + use<> {
        let (retrying, removing) = (self.state.clone(), self.state.clone());
        let id = workspace.id.clone();
        v_flex()
            .w_full()
            .gap_2()
            .child(
                Alert::warning(
                    "missing-folder",
                    "It was moved or deleted, or its disk is not connected.",
                )
                .title("The folder of the workspace is not on the disk"),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("retry-folder")
                            .small()
                            .label("Look again")
                            .tooltip("Look whether the folder is there now")
                            .on_click(move |_, _, cx| {
                                retrying.update(cx, AppState::retry_workspaces);
                            }),
                    )
                    .child(
                        Button::new("remove-workspace")
                            .small()
                            .label("Remove")
                            .tooltip("Remove the workspace from the list")
                            .on_click(move |_, _, cx| {
                                removing.update(cx, |state, cx| {
                                    state.remove_workspace(id.clone(), cx);
                                });
                            }),
                    ),
            )
    }

    /// What there is to do in a workspace that has only files.
    fn browse(&self) -> impl IntoElement + use<> {
        let state = self.state.clone();
        h_flex().child(
            Button::new("browse-files")
                .icon(IconName::Folder)
                .label("Browse files")
                .tooltip("Open the tree of files in the sidebar")
                .on_click(move |_, _, cx| {
                    state.update(cx, |state, cx| {
                        state.open_panel(Panel::FileExplorer, cx);
                    });
                }),
        )
    }

    /// The first start, or the last workspace was removed.
    fn no_workspace(&self) -> impl IntoElement + use<> {
        let state = self.state.clone();
        Empty::new()
            .size_full()
            .header(
                EmptyHeader::new()
                    .media(
                        EmptyMedia::new()
                            .with_variant(EmptyMediaVariant::Icon)
                            .child(Icon::new(IconName::FolderOpen)),
                    )
                    .title(EmptyTitle::new().child("No workspace yet"))
                    .description(EmptyDescription::new().child(
                        "A workspace is a folder with code. Add the first one, its files \
                         stay where they are.",
                    )),
            )
            .content(
                EmptyContent::new().child(
                    Button::new("add-first-workspace")
                        .primary()
                        .icon(IconName::Plus)
                        .label("Add workspace")
                        .tooltip("Choose a folder and add it as a workspace")
                        .on_click(move |_, _, cx| {
                            state.update(cx, AppState::choose_workspace);
                        }),
                ),
            )
    }

    fn activity(&self, cx: &Context<Self>) -> AnyElement {
        let state = self.state.read(cx);
        let (has_threads, has_runs) = (
            state.offers(Feature::Threads),
            state.offers(Feature::Workflows),
        );
        for (slot, is_offered, error) in [
            (Slot::Threads, has_threads, state.threads.error()),
            (Slot::Runs, has_runs, state.runs.error()),
        ] {
            if let Some(error) = error.filter(|_| is_offered) {
                let state = self.state.clone();
                return failed("retry-activity", error, move |_, _, cx| {
                    state.update(cx, |state, cx| state.retry(slot, cx));
                });
            }
        }
        let is_loading = (has_threads && state.threads.ready().is_none())
            || (has_runs && state.runs.ready().is_none());
        if is_loading {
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
                        state.update(cx, |state, cx| (item.open)(state, cx));
                    })
            }))
            .into_any_element()
    }
}

/// The number of items that meet the condition. A dash means there are no data.
fn count<T>(
    items: &Loadable<Vec<T>, BackendError>,
    is_counted: impl Fn(&T) -> bool,
) -> String {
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
            return page.child(match state.workspaces(cx) {
                Loadable::Failed(error) => {
                    let state = self.state.clone();
                    failed("retry-workspaces", error, move |_, _, cx| {
                        state.update(cx, AppState::retry_workspaces);
                    })
                }
                Loadable::Loading => loading(cx),
                Loadable::Ready(_) => self.no_workspace().into_any_element(),
            });
        };
        let has = |feature| state.offers(feature);
        let has_activity = has(Feature::Threads) || has(Feature::Workflows);
        let has_projects = has(Feature::Projects);
        let has_only_files = has(Feature::Files) && !has_activity;
        let loose = state.loose_worktrees();
        page.child(
            v_flex()
                .w_full()
                .gap_4()
                .child(self.header(workspace, cx))
                .when(workspace.missing, |this| {
                    this.child(self.missing(workspace))
                })
                .children(state.projects.error().filter(|_| has_projects).map(
                    |error| failed("retry-projects", error, retry(Slot::Projects)),
                ))
                .when(has_projects || has_activity, |this| {
                    this.child(self.cards(cx))
                })
                .when(has_projects && !loose.is_empty(), |this| {
                    let rows = loose
                        .into_iter()
                        .map(|it| worktree_row(it, &self.state, cx));
                    let rows = v_flex().gap_1().children(rows);
                    this.child(section("Worktrees without a project", div(), rows))
                })
                .when(has_activity, |this| {
                    this.child(section("Recent activity", div(), self.activity(cx)))
                })
                .when(has_only_files, |this| this.child(self.browse())),
        )
    }
}
